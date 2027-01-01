//! The content of the new folders that stays outside of the archive.

use std::{path::PathBuf, rc::Rc};

use gpui_kit::{
    App, Context, Div, InteractiveElement as _, ParentElement as _, Role, Stateful,
    StatefulInteractiveElement as _, Styled as _, Window,
    component::{Sizable as _, button::Button, h_flex, notification::Notification},
    div,
};
use valise_core::{Changes, EditOptions, LeftOutItem, LeftOutReason};

use super::{super::check::sentence, ArchiveView, bar::ROW_HEIGHT};
use crate::{
    assets::IconName,
    format,
    model::compression::exclusions,
    settings::Settings,
    theme::{BODY, scaled},
    ui::{
        dialogs::{Report, report},
        elements::{notification, quiet_icon},
    },
    work::Work,
};

/// The label of the buttons that show the items.
const SHOW: &str = "Show the items";

/// The items that the next save leaves out.
#[derive(Default)]
pub(super) struct LeftOut {
    items: Rc<Vec<LeftOutItem>>,
    /// What the latest search looked for.
    request: Request,
    /// A new search replaces the previous one.
    search: Option<Work>,
}

/// The values that decide which items stay outside.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Request {
    /// The paths on the disk, and the paths in the archive.
    additions: Vec<(PathBuf, String)>,
    exclusions: Vec<String>,
}

impl Request {
    fn new(changes: Option<&Changes>, exclusions: Vec<String>) -> Self {
        let additions = changes.into_iter().flat_map(|changes| {
            changes.additions().iter().map(|addition| {
                let folder = addition.folder.map(|id| changes.path(id) + "/");
                let path = folder.unwrap_or_default() + &addition.name;
                (addition.path.clone(), path)
            })
        });
        Self {
            additions: additions.collect(),
            exclusions,
        }
    }
}

/// Returns the names that stay outside of a new folder.
pub(super) fn current_exclusions(cx: &App) -> Vec<String> {
    let settings = Settings::get(cx);
    exclusions(settings.omits_mac_files, settings.omits_developer_files)
}

impl ArchiveView {
    /// Finds the items that stay outside. The user sees them before the save. The function
    /// has no effect if the additions and the settings are the same as before.
    pub(in crate::ui::archive) fn find_left_out(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let request = Request::new(self.edit.changes.as_ref(), current_exclusions(cx));
        if self.edit.left_out.request == request {
            return;
        }
        let changes = self.edit.changes.clone();
        let Some(changes) = changes.filter(|_| !request.additions.is_empty()) else {
            self.edit.left_out = LeftOut::default();
            return;
        };
        let options = EditOptions {
            exclusions: request.exclusions.clone(),
            ..EditOptions::default()
        };
        let search = Work::read(
            window,
            cx,
            move |control| changes.left_out(&options, control),
            |_, _, _| {},
            |this, result, _, cx| {
                let left_out = &mut this.edit.left_out;
                left_out.search = None;
                // The save finds the same error, and shows it before it changes a file.
                left_out.items = Rc::new(result.unwrap_or_else(|error| {
                    log::warn!("the new items are not readable: {error}");
                    Vec::new()
                }));
                cx.notify();
            },
        );
        self.edit.left_out.request = request;
        self.edit.left_out.search = Some(search);
    }

    /// Shows the number of the items that stay outside, and a button for their names. The line
    /// is part of a list, so the component `Alert` does not fit.
    pub(super) fn render_left_out(&self, cx: &App) -> Option<Stateful<Div>> {
        let items = self.edit.left_out.items.clone();
        if items.is_empty() {
            return None;
        }
        let title = title(items.len());
        let line = h_flex()
            .id("left-out")
            .role(Role::ListItem)
            .aria_label(title.clone())
            .h(scaled(ROW_HEIGHT))
            .w_full()
            .gap_2()
            .text_size(BODY)
            .child(quiet_icon(IconName::TriangleAlert, cx))
            .child(div().min_w_0().truncate().child(title))
            .child(
                Button::new("show-left-out")
                    .outline()
                    .xsmall()
                    .label(SHOW)
                    .on_click(move |_, window, cx| report(describe(&items), window, cx)),
            );
        Some(line)
    }
}

/// Creates the message about a saved archive. The message also names the items that stayed
/// outside.
pub(super) fn saved_notice(text: String, items: Vec<LeftOutItem>) -> Notification {
    if items.is_empty() {
        return notification(text, None);
    }
    let message = title(items.len());
    let items = Rc::new(items);
    notification(text, Some(message.into()))
        .autohide(false)
        .action(move |_, _, cx| {
            let items = items.clone();
            Button::new("show-saved-left-out")
                .outline()
                .small()
                .label(SHOW)
                .on_click(cx.listener(move |notice, _, window, cx| {
                    report(describe(&items), window, cx);
                    notice.dismiss(window, cx);
                }))
        })
}

fn title(count: usize) -> String {
    match count {
        1 => "1 item stays outside".to_owned(),
        count => format!("{} stay outside", format::count(count, "item")),
    }
}

fn describe(items: &[LeftOutItem]) -> Report {
    let mut text = "The archive gets the new folders without these items.".to_owned();
    if items
        .iter()
        .any(|item| item.reason == LeftOutReason::Excluded)
    {
        text.push_str(" You can change the excluded names in the settings.");
    }
    let rows = items.iter().map(|item| {
        let reason = sentence(&item.reason.to_string());
        (item.name.clone().into(), reason.into())
    });
    Report {
        title: title(items.len()).into(),
        text: text.into(),
        rows: rows.collect(),
        items: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_names_each_item_with_its_reason() {
        let item = |name: &str, reason| LeftOutItem {
            path: PathBuf::from("/x").join(name),
            name: name.to_owned(),
            reason,
        };
        let secret = item("trip/secret", LeftOutReason::NoPermission);
        let report = describe(std::slice::from_ref(&secret));
        assert_eq!(report.title, "1 item stays outside");
        assert!(!report.text.contains("settings"));
        let report = describe(&[secret, item("trip/target", LeftOutReason::Excluded)]);
        assert_eq!(report.title, "2 items stay outside");
        assert!(report.text.contains("settings"));
        let row = ("trip/target".into(), "The settings exclude the name".into());
        assert_eq!(report.rows[1], row);
    }
}
