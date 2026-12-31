//! The Valise user interface.
#![allow(
    missing_docs,
    missing_debug_implementations,
    reason = "the library exists only for the app and its tests"
)]

pub mod actions;
pub mod assets;
pub mod desktop;
pub mod format;
pub mod model;
pub mod settings;
#[cfg(test)]
mod testing;
pub mod theme;
pub mod ui;
pub mod windows;
pub mod work;

use std::{path::PathBuf, rc::Rc, time::Duration};

use futures_channel::mpsc;
use gpui_kit::{App, QuitMode};
use valise_macos::Service;

use crate::{assets::Assets, settings::Settings, work::QuitQuestion};

/// The time in which macOS sends the files that started the app.
const FILES_DELAY: Duration = Duration::from_millis(200);

/// Runs the app until the user closes its last window.
///
/// A second start shows the windows of the first one.
pub fn run() {
    if valise_macos::show_earlier_instance() {
        return;
    }
    let (sender, mut files) = mpsc::unbounded::<Vec<PathBuf>>();
    let app = gpui_kit::application()
        .with_assets(Assets)
        .with_quit_mode(QuitMode::Explicit);
    // The Finder and the Dock send files, also at the start of the app.
    app.on_open_urls(move |urls| {
        let files = urls
            .iter()
            .filter_map(|url| valise_macos::file_from_url(url))
            .collect();
        // The receiver exists until the app quits.
        let _ = sender.unbounded_send(files);
    });
    let question = QuitQuestion::default();
    question.install();
    app.run(move |cx| {
        Settings::load(cx);
        init(Rc::new(desktop::Mac), cx);
        question.follow(cx);
        windows::recover(cx);
        // The call can come during an update of the app, so the channel delays it.
        let (sender, mut services) = mpsc::unbounded();
        valise_macos::provide_services(move |service, files| {
            // The receiver exists until the app quits.
            let _ = sender.unbounded_send((service, files));
        });
        cx.spawn(async move |cx| {
            while let Ok((service, files)) = services.recv().await {
                cx.update(|cx| match service {
                    Service::Extract => windows::extract(files, cx),
                    Service::Compress => windows::compress(files, cx),
                });
            }
        })
        .detach();
        cx.spawn(async move |cx| {
            while let Ok(files) = files.recv().await {
                cx.update(|cx| windows::receive_from_finder(&files, cx));
            }
        })
        .detach();
        cx.spawn(async move |cx| {
            cx.background_executor().timer(FILES_DELAY).await;
            cx.update(|cx| {
                if !windows::has_windows(cx) {
                    windows::show_start(cx);
                }
            });
        })
        .detach();
        cx.activate(true);
    });
}

/// Prepares everything except for the settings, which the app must load first.
pub fn init(desktop: Rc<dyn desktop::Desktop>, cx: &mut App) {
    gpui_kit::init(cx);
    theme::init(cx);
    Settings::apply_text_size(cx);
    desktop::install(desktop, cx);
    actions::init(cx);
    windows::init(cx);
}
