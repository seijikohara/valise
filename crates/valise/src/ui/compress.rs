//! The window for a new archive.

mod form;
#[cfg(test)]
mod tests;

use std::path::{Path, PathBuf};

use gpui_kit::{
    App, AppContext as _, Bounds, Context, Entity, ExternalPaths, FocusHandle,
    InteractiveElement as _, IntoElement, ParentElement as _, PathPromptOptions, Pixels, Render,
    SharedString, Size, StatefulInteractiveElement as _, Styled as _, Subscription, Window, canvas,
    component::{
        ActiveTheme as _, Disableable as _, Icon, IndexPath, StyledExt as _,
        button::{Button, ButtonVariants as _},
        h_flex,
        input::{InputEvent, InputState},
        select::{SelectEvent, SelectState},
        v_flex,
    },
    div,
    prelude::FluentBuilder as _,
    px, size,
};
use valise_core::{Creation, Error, ExistingItem, Progress, Survey, create, survey};

use super::{
    chrome,
    dialogs::{Question, ask, ask_to_delete},
    elements::caption,
    progress::progress_bar,
};
use crate::{
    actions::dispatch,
    assets::IconName,
    desktop, format,
    model::compression::{Form, Split},
    settings::Settings,
    theme::{BODY, TITLE, TITLE_BAR_HEIGHT, scaled},
    windows,
    work::Work,
};

pub const WIDTH: f32 = 560.;
/// The height before the first drawing.
pub const INITIAL_HEIGHT: f32 = 520.;
/// The space between the window and the edges of the screen.
const SCREEN_MARGIN: f32 = 120.;
/// The space on both sides of the form.
const PADDING: f32 = 20.;

/// The content of the window for a new archive.
pub struct CompressView {
    focus: FocusHandle,
    form: Form,
    inputs: Inputs,
    /// What the archive will contain. `None` means that the app still counts.
    survey: Option<Result<Survey, Error>>,
    state: State,
    /// Whether the key that selected the size of the parts is still down. Its repetitions
    /// arrive in the field for another size, and must not start the work.
    is_key_down: bool,
    /// The size of the window for the content in the last drawing.
    size: Size<Pixels>,
    _surveying: Option<Work>,
    _subscriptions: Vec<Subscription>,
}

/// The text fields of the form.
struct Inputs {
    name: Entity<InputState>,
    password: Entity<InputState>,
    repeated: Entity<InputState>,
    split: Entity<SelectState<Vec<&'static str>>>,
    part_size: Entity<InputState>,
}

enum State {
    Editing { error: Option<SharedString> },
    Running { progress: Progress, work: Work },
    Done(Creation),
}

impl CompressView {
    pub fn new(paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        let form = Form::new(paths, Settings::get(cx));
        let inputs = Inputs {
            name: cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder("Name")
                    .default_value(form.name.clone())
            }),
            password: cx.new(|cx| {
                InputState::new(window, cx)
                    .masked(true)
                    .placeholder("Password")
            }),
            repeated: cx.new(|cx| {
                InputState::new(window, cx)
                    .masked(true)
                    .placeholder("The same password again")
            }),
            split: cx.new(|cx| {
                let position = Split::ALL.iter().position(|split| *split == form.split);
                let labels = Split::ALL.map(Split::label).to_vec();
                SelectState::new(labels, position.map(IndexPath::new), window, cx)
            }),
            part_size: cx.new(|cx| InputState::new(window, cx).placeholder("Size")),
        };
        inputs.name.update(cx, |name, cx| {
            name.focus(window, cx);
            name.select_all(window, cx);
        });
        let mut subscriptions = vec![
            windows::follow_appearance(window, cx),
            cx.subscribe_in(&inputs.split, window, |this, _, event, window, cx| {
                let SelectEvent::Confirm(label) = event;
                let split = Split::ALL
                    .into_iter()
                    .find(|split| Some(split.label()) == *label);
                if let Some(split) = split {
                    this.select_split(split, window, cx);
                }
            }),
        ];
        for input in [
            &inputs.name,
            &inputs.password,
            &inputs.repeated,
            &inputs.part_size,
        ] {
            subscriptions.push(
                cx.subscribe_in(input, window, |this, _, event, window, cx| match event {
                    InputEvent::Change => this.read_inputs(cx),
                    InputEvent::PressEnter { .. } if this.is_key_down => {}
                    InputEvent::PressEnter { .. } => this.start(None, window, cx),
                    InputEvent::Focus | InputEvent::Blur => {}
                }),
            );
        }
        let mut view = Self {
            focus,
            form,
            inputs,
            survey: None,
            state: State::Editing { error: None },
            is_key_down: false,
            size: size(px(WIDTH), px(INITIAL_HEIGHT)),
            _surveying: None,
            _subscriptions: subscriptions,
        };
        view.look_at_items(window, cx);
        view
    }

    fn read_inputs(&mut self, cx: &mut Context<Self>) {
        let text = |input: &Entity<InputState>| input.read(cx).value().to_string();
        self.form.name = text(&self.inputs.name);
        self.form.password = text(&self.inputs.password);
        self.form.repeated = text(&self.inputs.repeated);
        self.form.part_size = text(&self.inputs.part_size);
        self.clear_error();
        cx.notify();
    }

    fn clear_error(&mut self) {
        if let State::Editing { error } = &mut self.state {
            *error = None;
        }
    }

    /// Changes a choice of the user.
    fn change(
        &mut self,
        change: impl FnOnce(&mut Form),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let previous = self.form.clone();
        change(&mut self.form);
        self.clear_error();
        let has_same_content = previous.items == self.form.items
            && previous.omits_mac_files == self.form.omits_mac_files
            && previous.omits_developer_files == self.form.omits_developer_files;
        if !has_same_content {
            self.look_at_items(window, cx);
        }
        cx.notify();
    }

    fn select_split(&mut self, split: Split, window: &mut Window, cx: &mut Context<Self>) {
        self.change(|form| form.split = split, window, cx);
        if split == Split::Other {
            self.is_key_down = window.last_input_was_keyboard();
            self.inputs
                .part_size
                .update(cx, |input, cx| input.focus(window, cx));
        }
    }

    /// Counts the files, and checks their names.
    fn look_at_items(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.survey = None;
        if self.form.items.is_empty() {
            self._surveying = None;
            return;
        }
        let (items, options) = (self.form.items.clone(), self.form.options());
        self._surveying = Some(Work::read(
            window,
            cx,
            move |control| survey(&items, &options, control),
            |_, _, _| {},
            |this, result, _, cx| {
                this.survey = Some(result);
                cx.notify();
            },
        ));
    }

    fn is_editing(&self) -> bool {
        matches!(self.state, State::Editing { .. })
    }

    fn receive(&mut self, paths: &[PathBuf], window: &mut Window, cx: &mut Context<Self>) {
        if self.is_editing() {
            let paths = paths.to_vec();
            self.change(|form| form.add(paths), window, cx);
        }
    }

    /// Lets the user select more files.
    fn select_items(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let options = PathPromptOptions {
            files: true,
            directories: true,
            multiple: true,
            prompt: Some("Add".into()),
        };
        self.prompt(options, window, cx, |form, paths| form.add(paths));
    }

    fn select_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let options = PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Select".into()),
        };
        self.prompt(options, window, cx, |form, paths| {
            if let Some(folder) = paths.into_iter().next() {
                form.folder = folder;
            }
        });
    }

    fn prompt(
        &mut self,
        options: PathPromptOptions,
        window: &mut Window,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Form, Vec<PathBuf>) + 'static,
    ) {
        let paths = cx.prompt_for_paths(options);
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = paths.await {
                let _ = this.update_in(cx, |this, window, cx| {
                    // The work can start before the user answers.
                    if this.is_editing() {
                        this.change(|form| change(form, paths), window, cx);
                    }
                });
            }
        })
        .detach();
    }

    /// Creates the archive. `replaceable` is the file that the user allowed to replace.
    fn start(&mut self, replaceable: Option<&Path>, window: &mut Window, cx: &mut Context<Self>) {
        self.start_with(replaceable, Vec::new(), window, cx);
    }

    /// Creates the archive as [`Self::start`]. `may_delete` contains the files that the
    /// user allowed to delete if their volume has no Trash.
    fn start_with(
        &mut self,
        replaceable: Option<&Path>,
        may_delete: Vec<ExistingItem>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.is_editing() || self.form.problem().is_some() {
            return;
        }
        let items = self.form.items.clone();
        let destination = self.form.destination();
        let mut options = self.form.options();
        options.replaces = replaceable == Some(&destination);
        options.may_delete = may_delete;
        let desktop = desktop::get(cx);
        options.trash = Some(desktop.trash());
        options.recovery_folder = desktop.recovery_folder();
        let work = Work::start(
            window,
            cx,
            move |control| create(&items, &destination, &options, control),
            |this, new, cx| {
                if let State::Running { progress, .. } = &mut this.state {
                    *progress = new;
                    cx.notify();
                }
            },
            |this, result, window, cx| this.finish(result, window, cx),
        );
        self.state = State::Running {
            progress: Progress::default(),
            work,
        };
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn finish(
        &mut self,
        result: Result<Creation, Error>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.state = match result {
            Ok(creation) => State::Done(creation),
            Err(Error::Canceled) => State::Editing { error: None },
            Err(Error::AlreadyExists(path)) => {
                self.ask_to_replace(&format::name(&path), window, cx);
                State::Editing { error: None }
            }
            Err(Error::NotReplaced { items, reason }) => {
                self.ask_to_delete(items, &format::visible(&reason), window, cx);
                State::Editing { error: None }
            }
            Err(error) => State::Editing {
                error: Some(format::visible(&error.to_string()).into()),
            },
        };
        cx.notify();
    }

    fn ask_to_replace(&self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let question = Question {
            title: format!("Replace “{name}”?").into(),
            text: format!(
                "The folder {} contains a file with this name. The file moves to the Trash after \
                 the new archive is complete.",
                format::path(&self.form.folder)
            )
            .into(),
            button: "Replace".into(),
        };
        let view = cx.entity();
        // The user can select another folder before the answer.
        let destination = self.form.destination();
        let confirm = move |window: &mut Window, cx: &mut App| {
            view.update(cx, |this, cx| this.start(Some(&destination), window, cx));
        };
        ask(question, window, cx, confirm, |_, _| {});
    }

    fn ask_to_delete(
        &self,
        items: Vec<ExistingItem>,
        reason: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let view = cx.entity();
        let destination = self.form.destination();
        let files = items.clone();
        let confirm = move |window: &mut Window, cx: &mut App| {
            view.update(cx, |this, cx| {
                this.start_with(Some(&destination), files.clone(), window, cx);
            });
        };
        ask_to_delete(&items, reason, window, cx, confirm, |_, _| {});
    }

    /// Shows the number of files, and the button that starts the work.
    fn render_footer(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let problem = self.form.problem();
        let content = match (&self.survey, problem) {
            (_, Some(problem)) => problem.to_owned(),
            (None, _) => "Counting the files…".to_owned(),
            (Some(Err(error)), _) => format::visible(&error.to_string()),
            (Some(Ok(survey)), _) => describe(survey),
        };
        let has_error = matches!(self.survey, Some(Err(_)));
        h_flex()
            .flex_none()
            .w_full()
            .gap_4()
            .px(px(PADDING))
            .py_3()
            .border_t_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().sidebar)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(BODY)
                    .text_color(if has_error {
                        cx.theme().red
                    } else {
                        cx.theme().muted_foreground
                    })
                    .child(content),
            )
            .child(
                Button::new("create")
                    .primary()
                    .label("Compress")
                    .disabled(problem.is_some() || has_error)
                    .on_click(cx.listener(|this, _, window, cx| this.start(None, window, cx))),
            )
    }

    fn render_result(creation: &Creation, cx: &App) -> impl IntoElement + use<> {
        let name = creation.paths.first().map(|path| format::name(path));
        let mut size = format::size(creation.archive_size);
        if let Some(ratio) = format::ratio(creation.archive_size, creation.bytes) {
            size = format!(
                "{size}, {ratio} of the original {}",
                format::size(creation.bytes)
            );
        }
        let parts = creation.paths.len();
        let content = format::count(creation.files, "file");
        let content = if parts > 1 {
            format!("{content} in {parts} parts")
        } else {
            content
        };
        let skipped = creation.skipped.len();
        let paths = creation.paths.clone();
        v_flex()
            .items_center()
            .gap_4()
            .px(px(PADDING))
            .py_8()
            .child(
                Icon::new(IconName::CircleCheck)
                    .size_8()
                    .text_color(cx.theme().green),
            )
            .child(
                v_flex()
                    .w_full()
                    .items_center()
                    .gap_1()
                    .text_center()
                    .child(
                        div()
                            .max_w_full()
                            .text_size(TITLE)
                            .font_semibold()
                            .child(name.unwrap_or_default()),
                    )
                    .child(div().text_size(BODY).child(size))
                    .child(caption(content, cx))
                    .when(skipped > 0, |this| {
                        let items = format::count(skipped, "item");
                        this.child(caption(
                            format!("An archive cannot contain {items}, such as a socket"),
                            cx,
                        ))
                    }),
            )
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        Button::new("show-in-finder")
                            .primary()
                            .label("Show in Finder")
                            .on_click(move |_, _, cx| desktop::get(cx).reveal(&paths)),
                    )
                    .child(
                        Button::new("close")
                            .outline()
                            .label("Close")
                            .on_click(dispatch(crate::actions::CloseWindow)),
                    ),
            )
    }

    /// Gives the window the size of its content.
    fn fit(&mut self, height: Pixels, window: &mut Window, cx: &mut Context<Self>) {
        let screen = window
            .display(cx)
            .map_or(px(f32::MAX), |display| display.bounds().size.height);
        let height = height.min(screen - px(SCREEN_MARGIN)).ceil();
        let width = scaled(WIDTH).to_pixels(window.rem_size());
        let size = size(width, height);
        if size == self.size {
            return;
        }
        self.size = size;
        window.resize(size);
    }
}

/// Describes the content of the new archive.
fn describe(survey: &Survey) -> String {
    let files = format::count(survey.files, "file");
    let size = format::size(survey.bytes);
    match survey.excluded {
        0 => format!("{files}, {size}"),
        1 => format!("{files}, {size}. 1 item stays outside"),
        count => format!(
            "{files}, {size}. {} stay outside",
            format::count(count, "item")
        ),
    }
}

impl Render for CompressView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let title = match self.state {
            State::Editing { .. } => "New archive",
            State::Running { .. } => "Compressing",
            State::Done(_) => "The archive is ready",
        };
        let body = match &self.state {
            State::Done(creation) => Self::render_result(creation, cx).into_any_element(),
            _ => self.render_form(cx).into_any_element(),
        };
        let footer = match &self.state {
            State::Editing { .. } => Some(self.render_footer(cx).into_any_element()),
            State::Running { progress, .. } => {
                let view = cx.entity();
                let bar = progress_bar("Compressing", progress, cx, move |_, cx| {
                    view.update(cx, |this, _| {
                        if let State::Running { work, .. } = &this.state {
                            work.cancel();
                        }
                    });
                });
                Some(bar.into_any_element())
            }
            State::Done(_) => None,
        };
        // The window has the height of the title bar, the content, and the footer.
        let view = cx.entity().downgrade();
        let content = v_flex()
            .relative()
            .flex_none()
            .w_full()
            .child(body)
            .children(footer)
            .child(
                canvas(
                    move |bounds: Bounds<Pixels>, window, cx| {
                        let height = bounds.size.height + TITLE_BAR_HEIGHT;
                        window.defer(cx, move |window, cx| {
                            let _ = view.update(cx, |this, cx| this.fit(height, window, cx));
                        });
                    },
                    |_, (), _, _| {},
                )
                .absolute()
                .inset_0(),
            );
        chrome::frame(&self.focus, cx)
            .capture_key_up(cx.listener(|this, _, _, _| this.is_key_down = false))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                this.receive(paths.paths(), window, cx);
            }))
            .child(
                chrome::title_bar(cx)
                    .child(div().flex_1().text_size(BODY).font_semibold().child(title)),
            )
            .child(
                div()
                    .id("content")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(content),
            )
            .child(chrome::drop_target("Add to the archive", cx))
    }
}
