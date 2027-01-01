//! The window that extracts archives without showing their content.

#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};

use gpui_kit::{
    AnyElement, AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _,
    IntoElement, ParentElement as _, PathPromptOptions, Render, Role, SharedString, Size,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window,
    component::{
        ActiveTheme as _, Icon, Sizable as _, StyledExt as _,
        button::{Button, ButtonVariants as _},
        h_flex, v_flex,
    },
    div,
    prelude::FluentBuilder as _,
    px, size, text,
};
use valise_core::{Archive, Control, Error, OpenOptions, Selection};

use super::{
    chrome,
    elements::{BAR_PADDING, caption, icon_button, quiet_icon, status_bar},
    extraction, password,
    progress::progress_lines,
};
use crate::{
    actions::{CloseWindow, dispatch},
    assets::IconName,
    desktop, format,
    model::{ExtractJob, Step, extraction::destination},
    settings::Settings,
    theme::{BODY, TITLE_BAR_HEIGHT, scaled, text_scale},
    windows,
    work::Work,
};

const WIDTH: f32 = 440.;
const ROW_HEIGHT: f32 = 68.;
/// The largest number of lines below the name that fit in a row.
const DESCRIPTION_LINES: usize = 2;
/// The largest number of archives without a scroll bar.
const VISIBLE_ROWS: usize = 6;
const FOOTER_HEIGHT: f32 = 48.;
/// The smallest height leaves room for the questions.
const MIN_HEIGHT: f32 = 260.;

/// A list of archives. The app extracts one after the other.
pub struct ExtractView {
    focus: FocusHandle,
    rows: Vec<Row>,
    /// The number of all rows until now.
    count: usize,
    _subscriptions: [Subscription; 3],
}

struct Row {
    /// Identifies the row after the end of an earlier one. The focus of its buttons must not
    /// move to the next archive.
    id: usize,
    path: PathBuf,
    state: State,
}

enum State {
    Waiting,
    /// The app reads the list of the items.
    Reading {
        _work: Work,
    },
    /// The user enters the password for the names, or selects a folder.
    Asking,
    Running {
        job: Entity<ExtractJob>,
        _subscriptions: [Subscription; 2],
    },
    Done {
        text: SharedString,
        items: Vec<PathBuf>,
        /// Whether the user must see the row before the window closes.
        has_problem: bool,
    },
    Failed(SharedString),
}

impl State {
    fn is_final(&self) -> bool {
        matches!(self, Self::Done { .. } | Self::Failed(_))
    }

    fn has_problem(&self) -> bool {
        match self {
            Self::Done { has_problem, .. } => *has_problem,
            Self::Failed(_) => true,
            _ => false,
        }
    }
}

/// Returns the size of the window for a number of archives. `scale` is the result of
/// [`text_scale`].
pub fn window_size(count: usize, scale: f32) -> Size<gpui_kit::Pixels> {
    #[expect(clippy::cast_precision_loss, reason = "the number is small")]
    let rows = count.min(VISIBLE_ROWS) as f32 * ROW_HEIGHT;
    let height = f32::from(TITLE_BAR_HEIGHT) + (rows + FOOTER_HEIGHT) * scale;
    size(px(WIDTH * scale), px(height.max(MIN_HEIGHT * scale)))
}

impl ExtractView {
    pub fn new(paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let mut view = Self {
            focus,
            rows: Vec::new(),
            count: 0,
            _subscriptions: [
                windows::follow_appearance(window, cx),
                windows::follow_text_size(window, cx, |this: &Self, scale| {
                    window_size(this.rows.len(), scale)
                }),
                chrome::keep_focus(window, cx, |this| &this.focus),
            ],
        };
        view.add(paths, window, cx);
        view
    }

    /// Adds archives to the end of the list.
    pub fn add(&mut self, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        for path in paths {
            let is_known = self
                .rows
                .iter()
                .any(|row| row.path == path && !row.state.is_final());
            if !is_known {
                self.rows.push(Row {
                    id: self.count,
                    path,
                    state: State::Waiting,
                });
                self.count += 1;
            }
        }
        window.resize(window_size(self.rows.len(), text_scale(cx)));
        self.proceed(window, cx);
    }

    /// Starts the next archive, or closes the window after the last one.
    fn proceed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.notify();
        let is_active = |row: &Row| !row.state.is_final() && !matches!(row.state, State::Waiting);
        if self.rows.iter().any(is_active) {
            return;
        }
        let is_waiting = |row: &Row| matches!(row.state, State::Waiting);
        if let Some(position) = self.rows.iter().position(is_waiting) {
            let path = self.rows[position].path.clone();
            self.read(path, None, window, cx);
        } else if !self.rows.iter().any(|row| row.state.has_problem()) {
            window.defer(cx, |window, _| window.remove_window());
        }
    }

    /// Changes the state of a row. An archive that ended can be in the list again.
    fn set_state(&mut self, path: &Path, state: State, cx: &mut Context<Self>) {
        let row = self
            .rows
            .iter_mut()
            .find(|row| row.path == path && !row.state.is_final());
        if let Some(row) = row {
            row.state = state;
            cx.notify();
        }
    }

    /// Ends the work for an archive, and removes it from the list.
    fn stop(&mut self, position: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.rows.get(position) else {
            return;
        };
        if let State::Running { job, .. } = &row.state {
            // The job removes its unfinished files first.
            job.clone().update(cx, |job, cx| job.cancel(cx));
        } else {
            self.rows.remove(position);
            self.proceed(window, cx);
        }
    }

    fn remove(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        self.rows
            .retain(|row| row.path != path || row.state.is_final());
        self.proceed(window, cx);
    }

    fn read(
        &mut self,
        path: PathBuf,
        password: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let options = OpenOptions {
            password: password.clone(),
            language: desktop::get(cx).language(),
        };
        let work = Work::read(
            window,
            cx,
            {
                let path = path.clone();
                move |control| Archive::open(&path, &options, control)
            },
            |_, _, _| {},
            {
                let path = path.clone();
                move |this: &mut Self, result, window, cx| match result {
                    Ok(archive) => this.select_folder(path, archive, password, window, cx),
                    Err(Error::PasswordRequired) => this.ask_password(path, window, cx),
                    Err(error) => {
                        this.set_state(
                            &path,
                            State::Failed(format::visible(&error.to_string()).into()),
                            cx,
                        );
                        this.proceed(window, cx);
                    }
                }
            },
        );
        self.set_state(&path, State::Reading { _work: work }, cx);
    }

    /// Asks for the password of an archive with encrypted names.
    fn ask_password(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.set_state(&path, State::Asking, cx);
        let check = {
            let path = path.clone();
            move |password: &str, control: &Control| {
                let options = OpenOptions {
                    password: Some(password.to_owned()),
                    language: None,
                };
                Archive::open(&path, &options, control).map(|_| ())
            }
        };
        let (accepting, canceling) = (cx.entity(), cx.entity());
        let canceled = path.clone();
        password::ask(
            check,
            false,
            window,
            cx,
            move |password, window, cx| {
                accepting.update(cx, |this, cx| {
                    this.read(path.clone(), Some(password), window, cx);
                });
            },
            move |window, cx| {
                canceling.update(cx, |this, cx| this.remove(&canceled, window, cx));
            },
        );
    }

    /// Finds the folder for the items, and starts the extraction.
    fn select_folder(
        &mut self,
        path: PathBuf,
        archive: Archive,
        password: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The user can select all parts of a split archive in the Finder.
        let parts = archive.files();
        self.rows.retain(|row| {
            row.path == path || !matches!(row.state, State::Waiting) || !parts.contains(&row.path)
        });
        if let Some(folder) = destination(&path, Settings::get(cx)) {
            self.start(path, archive, password, folder, window, cx);
            return;
        }
        self.set_state(&path, State::Asking, cx);
        let folder = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(format!("Extract {}", format::name(&path)).into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let folder = match folder.await {
                Ok(Ok(Some(folders))) => folders.into_iter().next(),
                _ => None,
            };
            let _ = this.update_in(cx, |this, window, cx| match folder {
                Some(folder) => this.start(path, archive, password, folder, window, cx),
                None => this.remove(&path, window, cx),
            });
        })
        .detach();
    }
}

impl ExtractView {
    fn start(
        &mut self,
        path: PathBuf,
        archive: Archive,
        password: Option<String>,
        folder: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let damage = archive.damage().map(format::visible);
        let job =
            cx.new(|cx| ExtractJob::new(archive, Selection::All, folder, password, window, cx));
        let subscriptions = [
            cx.observe(&job, |_, _, cx| cx.notify()),
            cx.subscribe_in(&job, window, {
                let path = path.clone();
                move |this, job, step: &Step, window, cx| {
                    let state = match step {
                        Step::Canceled => {
                            this.remove(&path, window, cx);
                            return;
                        }
                        Step::Failed(error) => State::Failed(error.clone()),
                        Step::Done(extraction) => {
                            let text =
                                format!("Extracted {}", format::count(extraction.files, "file"));
                            let refused = extraction.refused.len();
                            let without_metadata = extraction.without_metadata.len();
                            let hidden = extraction.hidden_files.len();
                            let trash_problem = job.read(cx).trash_problem().cloned();
                            let text = match (&damage, refused) {
                                (Some(reason), _) => {
                                    format!("{text}. The archive is damaged: {reason}")
                                }
                                (None, 0) => match &trash_problem {
                                    Some(problem) => format!("{text}. {problem}"),
                                    None if without_metadata > 0 => {
                                        let title = extraction::metadata_title(without_metadata);
                                        format!("{text}. {title}")
                                    }
                                    None if hidden > 0 => {
                                        format!("{text}. {}", extraction::hidden_title(hidden))
                                    }
                                    None => text,
                                },
                                (None, count) => {
                                    // The list of the reasons is in front of the window.
                                    extraction::react(job, step, window, cx);
                                    format!("{text}. {}", extraction::refused_title(count))
                                }
                            };
                            State::Done {
                                text: text.into(),
                                items: extraction.items.clone(),
                                has_problem: refused > 0
                                    || damage.is_some()
                                    || without_metadata > 0
                                    || hidden > 0
                                    || trash_problem.is_some(),
                            }
                        }
                        step => {
                            extraction::react(job, step, window, cx);
                            return;
                        }
                    };
                    this.set_state(&path, state, cx);
                    this.proceed(window, cx);
                }
            }),
        ];
        let state = State::Running {
            job,
            _subscriptions: subscriptions,
        };
        self.set_state(&path, state, cx);
    }

    /// Shows an archive with its progress. The user cannot select a row, so the component
    /// `List` does not fit.
    fn render_row(&self, position: usize, row: &Row, cx: &mut Context<Self>) -> AnyElement {
        let name = format::name(&row.path);
        let theme = cx.theme();
        let stop = |cx: &mut Context<Self>| {
            icon_button(("stop", row.id), IconName::X, format!("Stop {name}"))
                .on_click(cx.listener(move |this, _, window, cx| this.stop(position, window, cx)))
        };
        let (icon, content, action) = match &row.state {
            State::Waiting => (
                quiet_icon(IconName::FileArchive, cx),
                lines(&name, caption("Waiting", cx)),
                Some(stop(cx)),
            ),
            State::Reading { .. } | State::Asking => (
                quiet_icon(IconName::FileArchive, cx),
                lines(&name, caption("Reading the archive…", cx)),
                matches!(row.state, State::Reading { .. }).then(|| stop(cx)),
            ),
            State::Running { job, .. } => (
                quiet_icon(IconName::FileArchive, cx),
                progress_lines(&name, job.read(cx).progress(), cx),
                Some(stop(cx)),
            ),
            State::Done {
                text,
                items,
                has_problem,
            } => {
                let icon = if *has_problem {
                    Icon::new(IconName::TriangleAlert).text_color(theme.yellow)
                } else {
                    Icon::new(IconName::CircleCheck).text_color(theme.green)
                };
                let items = items.clone();
                let show = icon_button(("show", row.id), IconName::Folder, "Show in Finder")
                    .on_click(move |_, _, cx| desktop::get(cx).reveal(&items));
                (
                    icon.small(),
                    lines(
                        &name,
                        caption(text.clone(), cx).line_clamp(DESCRIPTION_LINES),
                    ),
                    Some(show),
                )
            }
            State::Failed(error) => (
                Icon::new(IconName::CircleAlert)
                    .small()
                    .text_color(theme.red),
                lines(
                    &name,
                    caption(error.clone(), cx).line_clamp(DESCRIPTION_LINES),
                ),
                None,
            ),
        };
        h_flex()
            .id(("extraction", row.id))
            .role(Role::ListItem)
            .aria_label(name)
            .h(scaled(ROW_HEIGHT))
            .w_full()
            .gap_3()
            .px_4()
            .when(position > 0, |this| {
                this.border_t_1().border_color(cx.theme().border)
            })
            .child(div().flex_none().child(icon))
            .child(div().flex_1().min_w_0().child(content))
            .children(action)
            .into_any_element()
    }
}

/// Shows the name of an archive above its state. VoiceOver reads the name of the row.
fn lines(name: &str, state: impl IntoElement) -> gpui_kit::Div {
    v_flex()
        .w_full()
        .gap_0p5()
        .text_size(BODY)
        .child(
            div()
                .w_full()
                .truncate()
                .font_medium()
                .child(name.to_owned()),
        )
        .child(state)
}

impl Render for ExtractView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let has_ended = self.rows.iter().all(|row| row.state.is_final());
        let title = if has_ended {
            "The extraction has ended"
        } else {
            "Extracting"
        };
        let rows: Vec<AnyElement> = self
            .rows
            .iter()
            .enumerate()
            .map(|(position, row)| self.render_row(position, row, cx))
            .collect();
        chrome::frame(&self.focus, cx)
            .child(
                chrome::title_bar(cx).child(
                    div()
                        .flex_1()
                        .text_size(BODY)
                        .font_semibold()
                        .child(text!(title)),
                ),
            )
            .child(
                div()
                    .id("extractions")
                    .role(Role::List)
                    .aria_label("Archives")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .children(rows),
            )
            .when(has_ended, |this| {
                let close = Button::new("close-window")
                    .primary()
                    .small()
                    .label("Close")
                    .on_click(dispatch(CloseWindow));
                this.child(status_bar(BAR_PADDING, div(), [close]).h(scaled(FOOTER_HEIGHT)))
            })
    }
}
