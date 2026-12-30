//! The test of an archive. It reads all items, and writes no file.

use gpui_kit::{
    AnyElement, Context, IntoElement as _, Window,
    component::{
        WindowExt as _,
        notification::{Notification, NotificationType},
    },
};
use valise_core::{Control, Error, Progress, Verification};

use super::ArchiveView;
use crate::{
    format,
    model::extraction::check_password,
    ui::{
        dialogs::{Report, report},
        password,
        progress::progress_bar,
    },
    work::Work,
};

/// The identity of the messages. A new message replaces the previous one.
struct CheckNotice;

/// A running test.
pub struct Check {
    progress: Progress,
    _work: Work,
}

impl ArchiveView {
    /// Reads all items, and tells the user which ones are damaged.
    pub(super) fn check(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(archive) = self.archive().cloned() else {
            return;
        };
        if self.is_busy() {
            return;
        }
        if archive.is_encrypted() && self.password.is_none() {
            self.ask_password(false, |this, window, cx| this.check(window, cx), window, cx);
            return;
        }
        let password = self.password.clone();
        let work = Work::read(
            window,
            cx,
            move |control| archive.verify(password.as_deref(), control),
            |this, progress, cx| {
                if let Some(check) = &mut this.check {
                    check.progress = progress;
                    cx.notify();
                }
            },
            |this, result, window, cx| {
                this.check = None;
                this.end_check(result, window, cx);
                cx.notify();
            },
        );
        self.check = Some(Check {
            progress: Progress::default(),
            _work: work,
        });
        cx.notify();
    }

    fn end_check(
        &mut self,
        result: Result<Verification, Error>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(result) if result.is_intact() => {
                let files = format::count(result.intact, "file");
                let notice = Notification::new()
                    .id::<CheckNotice>()
                    .with_type(NotificationType::Success)
                    .title("The archive has no errors")
                    .message(format!("Valise read {files}"));
                window.push_notification(notice, cx);
            }
            Ok(result) => report(damage(result, &format::name(&self.path)), window, cx),
            Err(Error::PasswordRequired | Error::WrongPassword) => {
                let is_wrong = self.password.take().is_some();
                self.ask_password(
                    is_wrong,
                    |this, window, cx| this.check(window, cx),
                    window,
                    cx,
                );
            }
            Err(Error::Canceled) => {}
            Err(error) => {
                let notice = Notification::new()
                    .id::<CheckNotice>()
                    .with_type(NotificationType::Error)
                    .title("The test failed")
                    .message(format::visible(&error.to_string()))
                    .autohide(false);
                window.push_notification(notice, cx);
            }
        }
    }

    /// Asks for the password, and remembers it until the window closes.
    pub(super) fn ask_password(
        &mut self,
        is_wrong: bool,
        then: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(archive) = self.archive().cloned() else {
            return;
        };
        let view = cx.entity();
        let accept = move |password, window: &mut Window, cx: &mut gpui_kit::App| {
            view.update(cx, |this, cx| {
                this.password = Some(password);
                then(this, window, cx);
                cx.notify();
            });
        };
        let check =
            move |password: &str, control: &Control| check_password(&archive, password, control);
        password::ask(check, is_wrong, window, cx, accept, |_, _| {});
    }

    pub(super) fn render_check(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let check = self.check.as_ref()?;
        let view = cx.entity();
        let bar = progress_bar("Testing", &check.progress, cx, move |_, cx| {
            view.update(cx, |this, cx| {
                // The end of the work cancels it.
                this.check = None;
                cx.notify();
            });
        });
        Some(bar.into_any_element())
    }
}

/// Describes the damaged items.
fn damage(result: Verification, name: &str) -> Report {
    let title = match result.damaged.len() {
        0 => "The archive is damaged".to_owned(),
        1 => "1 file is damaged".to_owned(),
        count => format!("{} are damaged", format::count(count, "file")),
    };
    let intact = format::count(result.intact, "other file");
    let text = if result.damaged.is_empty() {
        "Valise cannot tell which items have wrong data. Get a new copy of the archive.".to_owned()
    } else {
        format!("Valise read {intact} without an error. Get a new copy of the archive.")
    };
    let archive = result
        .archive_damage
        .map(|reason| (name.to_owned(), reason));
    let items = result
        .damaged
        .into_iter()
        .map(|item| (item.path, item.reason));
    Report {
        title: title.into(),
        text: text.into(),
        rows: archive
            .into_iter()
            .chain(items)
            .map(|(path, reason)| (path.into(), sentence(&reason).into()))
            .collect(),
        items: Vec::new(),
    }
}

/// Starts an explanation of a decoder with a capital letter.
fn sentence(text: &str) -> String {
    let mut characters = text.chars();
    characters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(characters).collect()
    })
}
