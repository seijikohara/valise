//! The window of an archive.

mod band;
mod check;
mod details;
mod drag;
mod edit;
mod encoding;
mod list;
#[cfg(test)]
mod tests;
mod title;

use std::{collections::HashSet, path::PathBuf, sync::Arc};

use gpui_kit::{
    AnyElement, App, AppContext as _, AsyncWindowContext, Context, Div, Entity, ExternalPaths,
    FocusHandle, InteractiveElement as _, IntoElement, ParentElement as _, PathPromptOptions,
    Pixels, Render, ScrollHandle, ScrollStrategy, SharedString, Size, Stateful, Styled as _,
    Subscription, UniformListScrollHandle, Window,
    component::{
        alert::AlertVariant,
        empty::EmptyContent,
        h_flex,
        input::{InputEvent, InputState},
        v_flex,
    },
    div,
    prelude::FluentBuilder as _,
    px, size,
};
use valise_core::{Archive, Control, EntryId, Error, NameEncoding, OpenOptions};

use self::{check::Check, details::Details};
use super::{
    chrome,
    elements::{alert, empty, reading},
    extraction,
    password::{PasswordForm, Submit},
    progress::progress_bar,
    selection::Selection,
};
use crate::{
    actions::{
        AddFiles, DiscardChanges, Extract, ExtractTo, Find, Reload, RemoveItems, RenameItem,
        RevertItems, SaveChanges, SelectNext, SelectPrevious, ShowInFinder, TestArchive,
        ToggleMacMetadata,
    },
    assets::IconName,
    desktop, format,
    model::{Band, ExtractJob, Listing, Row, Sort, Step, extraction::destination},
    settings::Settings,
    theme::{BODY, scaled},
    windows,
    work::Work,
};

pub const WINDOW_SIZE: Size<Pixels> = size(px(880.), px(580.));
pub const MIN_WINDOW_SIZE: Size<Pixels> = size(px(640.), px(420.));

/// The width of the form for the password of an archive with encrypted names.
const PASSWORD_WIDTH: f32 = 360.;

/// The content of the window of an archive.
pub struct ArchiveView {
    path: PathBuf,
    focus: FocusHandle,
    state: State,
    /// The password of this archive. The app never saves it.
    password: Option<String>,
    search: Entity<InputState>,
    list: List,
    details: Details,
    /// The encoding that the user selected.
    encoding: Option<NameEncoding>,
    /// The work of a new encoding.
    decoding: Option<Work>,
    /// The number of the latest list. The result of an earlier one can arrive late.
    generation: usize,
    shows_encodings: bool,
    encoding_scroll: ScrollHandle,
    /// Whether the user selects a folder for the items.
    selects_folder: bool,
    job: Option<Entity<ExtractJob>>,
    check: Option<Check>,
    drops: drag::Drops,
    edit: edit::Edit,
    _subscriptions: Vec<Subscription>,
    _job_subscriptions: Vec<Subscription>,
}

/// What the window knows about the archive.
enum State {
    Reading {
        fraction: Option<f32>,
        _work: Work,
    },
    /// The names are encrypted.
    Locked {
        form: Entity<PasswordForm>,
        /// The try with the last password.
        work: Option<Work>,
        _subscription: Subscription,
    },
    Failed(SharedString),
    Open(Arc<Loaded>),
}

/// An archive that the window shows.
struct Loaded {
    listing: Listing,
    band: Option<Band>,
}

/// The list of the items.
struct List {
    focus: FocusHandle,
    scroll: UniformListScrollHandle,
    /// The folders whose content is visible.
    open: HashSet<EntryId>,
    sort: Sort,
    rows: Vec<Row>,
    /// The items of `rows`.
    order: Vec<EntryId>,
    selection: Selection<EntryId>,
}

/// The state of the list that survives a new reading of the archive.
#[derive(Clone, Default)]
struct Kept {
    open: HashSet<String>,
    selected: HashSet<String>,
    /// Whether the list had the focus. The focus of a button must not move to the list,
    /// where the next Return would start an extraction.
    has_focus: bool,
}

impl ArchiveView {
    pub fn new(path: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search"));
        let subscriptions = vec![
            windows::follow_appearance(window, cx),
            // In the list, the next Return would start an extraction.
            chrome::keep_focus(window, cx, |this| &this.focus),
            cx.observe_global_in::<Settings>(window, |this, window, cx| {
                this.update_rows(cx);
                this.find_left_out(window, cx);
            }),
            cx.subscribe_in(&search, window, |this, _, event, window, cx| match event {
                InputEvent::Change => this.update_rows(cx),
                InputEvent::PressEnter { .. } => this.focus_results(window, cx),
                InputEvent::Focus | InputEvent::Blur => {}
            }),
            cx.observe_in(&cx.entity(), window, |this, _, window, cx| {
                this.update_details(window, cx);
            }),
            cx.observe_window_bounds(window, |_, window, cx| {
                windows::remember_size(window.viewport_size(), cx);
                cx.notify();
            }),
        ];
        let mut view = Self {
            path,
            focus,
            state: State::Failed(SharedString::default()),
            password: None,
            search,
            list: List {
                focus: cx.focus_handle(),
                scroll: UniformListScrollHandle::new(),
                open: HashSet::new(),
                sort: Sort::default(),
                rows: Vec::new(),
                order: Vec::new(),
                selection: Selection::default(),
            },
            details: Details::default(),
            encoding: None,
            decoding: None,
            generation: 0,
            shows_encodings: false,
            encoding_scroll: ScrollHandle::new(),
            selects_folder: false,
            job: None,
            check: None,
            drops: drag::Drops::default(),
            edit: edit::Edit::default(),
            _subscriptions: subscriptions,
            _job_subscriptions: Vec::new(),
        };
        let work = view.start_reading(None, None, window, cx);
        view.state = State::Reading {
            fraction: None,
            _work: work,
        };
        view
    }

    fn content(&self) -> Option<&Arc<Loaded>> {
        match &self.state {
            State::Open(content) => Some(content),
            _ => None,
        }
    }

    fn listing(&self) -> Option<&Listing> {
        self.content().map(|content| &content.listing)
    }

    /// Returns the archive after the window has read it.
    pub fn archive(&self) -> Option<&Archive> {
        self.listing().map(Listing::archive)
    }

    /// Reads the archive again, and keeps the open folders and the selection. Unsaved
    /// changes are a question, because they belong to the old list.
    fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.edit.is_saving() {
            return;
        }
        if self.edit.changes.is_some() {
            self.ask_to_discard(Self::reload, window, cx);
            return;
        }
        let kept = self.listing().map(|listing| {
            let path = |id: &EntryId| listing.archive().entry_path(*id);
            Kept {
                open: self.list.open.iter().map(path).collect(),
                selected: self
                    .list
                    .selection
                    .in_order(&self.list.order)
                    .iter()
                    .map(path)
                    .collect(),
                has_focus: self.list.focus.is_focused(window),
            }
        });
        // The list of the encodings would open again after the reading.
        self.shows_encodings = false;
        let work = self.start_reading(self.password.clone(), kept, window, cx);
        self.state = State::Reading {
            fraction: None,
            _work: work,
        };
        cx.notify();
    }

    /// Returns the number of a new list. The results with other numbers have no effect.
    fn next_generation(&mut self) -> usize {
        self.generation += 1;
        self.generation
    }

    fn start_reading(
        &mut self,
        password: Option<String>,
        kept: Option<Kept>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Work {
        let path = self.path.clone();
        let options = OpenOptions {
            password: password.clone(),
            language: desktop::get(cx).language(),
        };
        let encoding = self.encoding;
        let generation = self.next_generation();
        let takes_focus = kept.as_ref().is_none_or(|kept| kept.has_focus);
        let perform = move |control: &Control| {
            let mut archive = Archive::open(&path, &options, control)?;
            if let Some(encoding) = encoding.filter(|_| archive.encoding().is_some()) {
                archive = archive.with_encoding(encoding)?;
            }
            let listing = Listing::new(archive);
            let ids = kept.map(|kept| {
                let archive = listing.archive();
                let mut found: (HashSet<EntryId>, Vec<EntryId>) = Default::default();
                for id in archive.ids() {
                    let path = archive.entry_path(id);
                    if kept.open.contains(&path) {
                        found.0.insert(id);
                    }
                    if kept.selected.contains(&path) {
                        found.1.push(id);
                    }
                }
                found
            });
            let band = Band::new(&listing);
            Ok((Arc::new(Loaded { listing, band }), ids))
        };
        Work::read(
            window,
            cx,
            perform,
            |this, progress, cx| {
                if let State::Reading { fraction, .. } = &mut this.state {
                    *fraction = progress.fraction();
                    cx.notify();
                }
            },
            move |this, result, window, cx| match result {
                _ if this.generation != generation => {}
                Ok((content, ids)) => {
                    this.password = password;
                    this.show(content, ids, takes_focus, window, cx);
                }
                Err(error) => this.show_error(&error, window, cx),
            },
        )
    }

    /// Shows a new list. `takes_focus` lets the list have the focus that no other element
    /// needs.
    fn show(
        &mut self,
        content: Arc<Loaded>,
        ids: Option<(HashSet<EntryId>, Vec<EntryId>)>,
        takes_focus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (open, selected) = ids.unwrap_or_else(|| {
            let folder = content.listing.only_folder();
            (folder.into_iter().collect(), Vec::new())
        });
        self.state = State::Open(content);
        self.list.open = open;
        self.list.selection.clear();
        self.list.selection.select_all(&selected);
        self.update_rows(cx);
        // The user can already type a search.
        let is_free = self.focus.is_focused(window) || !self.focus.contains_focused(window, cx);
        if takes_focus && is_free {
            self.list.focus.focus(window, cx);
        }
    }

    fn show_error(&mut self, error: &Error, window: &mut Window, cx: &mut Context<Self>) {
        match error {
            Error::PasswordRequired | Error::WrongPassword => {
                if let State::Locked { form, work, .. } = &mut self.state {
                    *work = None;
                    form.update(cx, |form, cx| {
                        form.show_error(error.to_string(), window, cx);
                    });
                } else {
                    let form = cx.new(|cx| PasswordForm::new("Open", window, cx));
                    form.update(cx, |form, cx| form.focus(window, cx));
                    let subscription =
                        cx.subscribe_in(&form, window, |this, _, Submit(password), window, cx| {
                            let next = this.start_reading(Some(password.clone()), None, window, cx);
                            if let State::Locked { work, .. } = &mut this.state {
                                *work = Some(next);
                            }
                        });
                    self.state = State::Locked {
                        form,
                        work: None,
                        _subscription: subscription,
                    };
                }
            }
            error => self.state = State::Failed(format::visible(&error.to_string()).into()),
        }
        cx.notify();
    }

    /// Computes the visible rows after a change of the archive or of the view.
    fn update_rows(&mut self, cx: &mut Context<Self>) {
        let Some(content) = self.content().cloned() else {
            return;
        };
        let shows_metadata = Settings::get(cx).shows_mac_metadata;
        let query = self.search.read(cx).value();
        let list = &mut self.list;
        list.rows = if query.trim().is_empty() {
            content.listing.tree(&list.open, list.sort, shows_metadata)
        } else {
            content
                .listing
                .search(query.trim(), list.sort, shows_metadata)
        };
        list.order = list.rows.iter().map(|row| row.id).collect();
        cx.notify();
    }

    /// Returns whether the list shows the result of a search.
    fn is_searching(&self, cx: &App) -> bool {
        !self.search.read(cx).value().trim().is_empty()
    }

    fn focus_search(&mut self, _: &Find, window: &mut Window, cx: &mut Context<Self>) {
        self.search.update(cx, |search, cx| {
            search.focus(window, cx);
            search.select_all(window, cx);
        });
    }

    fn focus_results(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.list.focus.focus(window, cx);
        if let Some(id) = self.list.order.first().copied() {
            self.list.selection.select(id);
            self.list.scroll.scroll_to_item(0, ScrollStrategy::Top);
        }
        cx.notify();
    }

    /// Selects items, and shows the first one in the tree.
    fn reveal(&mut self, ids: &[EntryId], window: &mut Window, cx: &mut Context<Self>) {
        let Some(content) = self.content().cloned() else {
            return;
        };
        self.search
            .update(cx, |search, cx| search.set_value("", window, cx));
        for id in ids {
            let mut parent = content.listing.entry(*id).parent;
            while let Some(id) = parent {
                self.list.open.insert(id);
                parent = content.listing.entry(id).parent;
            }
        }
        self.update_rows(cx);
        self.list.selection.clear();
        self.list.selection.select_all(ids);
        self.list.focus.focus(window, cx);
        if let Some(position) = self.list.order.iter().position(|id| ids.contains(id)) {
            self.list
                .scroll
                .scroll_to_item(position, ScrollStrategy::Center);
        }
        cx.notify();
    }

    /// Returns the selected items in the order of the list.
    fn selected(&self) -> Vec<EntryId> {
        self.list.selection.in_order(&self.list.order)
    }

    /// Returns the selected items without the items inside another selected one.
    fn selected_tops(&self) -> Vec<EntryId> {
        let Some(listing) = self.listing() else {
            return Vec::new();
        };
        let selection = &self.list.selection;
        let is_covered = |id: EntryId| {
            std::iter::successors(listing.entry(id).parent, |id| listing.entry(*id).parent)
                .any(|parent| selection.contains(&parent))
        };
        let mut tops = self.selected();
        tops.retain(|id| !is_covered(*id));
        tops
    }

    fn is_busy(&self) -> bool {
        self.selects_folder || self.job.is_some() || self.check.is_some() || self.edit.is_saving()
    }

    /// Extracts the selection, or everything. `asks` lets the user select a folder.
    fn extract(&mut self, asks: bool, window: &mut Window, cx: &mut Context<Self>) {
        // The disk must not get other names than the ones that the user selected.
        if self.is_busy() || self.decoding.is_some() {
            return;
        }
        // The identifiers of the items belong to this list. The window can show another
        // one before the user selects a folder.
        let Some(archive) = self.archive().cloned() else {
            return;
        };
        let ids = self.selected_tops();
        let selection = if ids.is_empty() {
            valise_core::Selection::All
        } else {
            valise_core::Selection::Items(ids)
        };
        match destination(&self.path, Settings::get(cx)).filter(|_| !asks) {
            Some(folder) => self.start_job(archive, selection, folder, window, cx),
            None => {
                self.selects_folder = true;
                cx.notify();
                let folder = cx.prompt_for_paths(PathPromptOptions {
                    files: false,
                    directories: true,
                    multiple: false,
                    prompt: Some("Extract".into()),
                });
                cx.spawn_in(window, async move |this, cx: &mut AsyncWindowContext| {
                    let folder = match folder.await {
                        Ok(Ok(Some(folders))) => folders.into_iter().next(),
                        _ => None,
                    };
                    let _ = this.update_in(cx, |this, window, cx| {
                        this.selects_folder = false;
                        if let Some(folder) = folder {
                            this.start_job(archive, selection, folder, window, cx);
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
        }
    }

    /// Extracts items of `archive`. The window can show another list in the meantime.
    pub fn start_job(
        &mut self,
        archive: Archive,
        selection: valise_core::Selection,
        folder: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let password = self.password.clone();
        let job = cx.new(|cx| ExtractJob::new(archive, selection, folder, password, window, cx));
        self._job_subscriptions = vec![
            cx.observe(&job, |_, _, cx| cx.notify()),
            cx.subscribe_in(&job, window, |this, job, step: &Step, window, cx| {
                extraction::react(job, step, window, cx);
                if step.is_final() {
                    if let (Step::Done(_), Some(password)) = (step, job.read(cx).password()) {
                        this.password = Some(password.to_owned());
                    }
                    this.job = None;
                    cx.notify();
                }
            }),
        ];
        self.job = Some(job);
        cx.notify();
    }

    fn render_content(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        match &self.state {
            State::Reading { fraction, .. } => {
                let text = fraction.map_or_else(
                    || "Reading the archive…".to_owned(),
                    |fraction| {
                        let percent = format::percent(f64::from(fraction) * 100.);
                        format!("Reading the archive… {percent}")
                    },
                );
                reading(text, cx).into_any_element()
            }
            State::Locked { form, .. } => render_locked(form),
            State::Failed(error) => {
                let title = "Valise cannot open this file";
                empty(IconName::CircleAlert, title, Some(error.clone())).into_any_element()
            }
            State::Open(content) => self.render_archive(content, window, cx),
        }
    }

    /// Returns the height that the list of the items keeps in a low window. The list of the
    /// changes gets the rest.
    fn lowest_height(&self) -> f32 {
        let is_running = self.is_busy() || self.is_dropping();
        match &self.edit.changes {
            None => 0.,
            // The progress of the operation also needs space.
            Some(_) if is_running => list::height(2.),
            Some(_) => list::height(3.),
        }
    }

    fn render_archive(
        &self,
        content: &Arc<Loaded>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let damage = content.listing.archive().damage().map(|reason| {
            let text = format!(
                "The archive is damaged: {}. The list contains only the readable items.",
                format::visible(reason)
            );
            alert("damage", IconName::TriangleAlert, AlertVariant::Error, text)
                .border_x_0()
                .border_t_0()
                .px_4()
                .text_size(BODY)
        });
        // A question in front of the window waits in all other steps.
        let is_running = |job: &&Entity<ExtractJob>| matches!(job.read(cx).step(), Step::Running);
        let job = self.job.as_ref().filter(is_running).map(|job| {
            let progress = job.read(cx).progress().clone();
            let job = job.clone();
            progress_bar("Extracting", &progress, cx, move |_, cx| {
                job.update(cx, |job, cx| job.cancel(cx));
            })
        });
        v_flex()
            .size_full()
            .children(damage)
            .children(self.render_band(content, window, cx))
            .child(
                h_flex()
                    .flex_1()
                    .min_h(scaled(self.lowest_height()))
                    .w_full()
                    .items_stretch()
                    .child(self.render_list(content, window, cx))
                    .children(self.render_details(content, cx)),
            )
            .children(job)
            .children(self.render_check(cx))
            .children(self.render_drops(cx))
            .children(self.render_changes(cx))
            .into_any_element()
    }
}

fn render_locked(form: &Entity<PasswordForm>) -> AnyElement {
    let title = "The names in this archive are encrypted";
    empty(IconName::Lock, title, None)
        .content(
            EmptyContent::new()
                .max_w(scaled(PASSWORD_WIDTH))
                .text_size(BODY)
                .text_left()
                .child(form.clone()),
        )
        .into_any_element()
}

impl ArchiveView {
    /// Adds the commands for the content of the archive that have an effect now.
    fn add_change_commands(&self, frame: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        let has_selection = !self.selected().is_empty();
        frame
            .on_action(cx.listener(|this, _: &AddFiles, window, cx| {
                this.select_additions(window, cx);
            }))
            .when(self.renamed_item().is_some(), |this| {
                this.on_action(cx.listener(|this, _: &RenameItem, window, cx| {
                    this.ask_name(window, cx);
                }))
            })
            .when(has_selection, |this| {
                this.on_action(cx.listener(|this, _: &RemoveItems, window, cx| {
                    this.remove_selection(window, cx);
                }))
            })
            .when(self.edit.changes.is_some(), |this| {
                this.when(has_selection, |this| {
                    this.on_action(cx.listener(|this, _: &RevertItems, window, cx| {
                        this.revert_selection(window, cx);
                    }))
                })
                .on_action(cx.listener(|this, _: &SaveChanges, window, cx| {
                    this.ask_to_save(window, cx);
                }))
                .on_action(cx.listener(|this, _: &DiscardChanges, window, cx| {
                    this.ask_to_discard(|_, _, _| {}, window, cx);
                }))
            })
    }
}

impl Render for ArchiveView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let frame = chrome::frame(&self.focus, cx)
            .on_drop(|paths: &ExternalPaths, _, cx| windows::receive(paths.paths(), cx))
            .on_action(cx.listener(|this, _: &Reload, window, cx| this.reload(window, cx)))
            .on_action(cx.listener(|this, _: &ShowInFinder, _, cx| {
                desktop::get(cx).reveal(std::slice::from_ref(&this.path));
            }));
        let has_encoding = self
            .listing()
            .is_some_and(|listing| listing.archive().encoding().is_some());
        let frame = if has_encoding {
            frame.on_action(cx.listener(Self::show_encodings))
        } else {
            frame
        };
        let frame = if self.listing().is_some() {
            self.add_change_commands(frame, cx)
                .on_action(cx.listener(Self::focus_search))
                .on_action(cx.listener(|this, _: &SelectNext, window, cx| {
                    this.step_from_window(1, window, cx);
                }))
                .on_action(cx.listener(|this, _: &SelectPrevious, window, cx| {
                    this.step_from_window(-1, window, cx);
                }))
                .on_action(cx.listener(|this, _: &Extract, window, cx| {
                    this.extract(false, window, cx);
                }))
                .on_action(cx.listener(|this, _: &ExtractTo, window, cx| {
                    this.extract(true, window, cx);
                }))
                .on_action(cx.listener(|this, _: &TestArchive, window, cx| {
                    this.check(window, cx);
                }))
                .on_action(Self::toggle_details)
                .on_action(|_: &ToggleMacMetadata, _, cx| {
                    Settings::update(cx, |values| {
                        values.shows_mac_metadata = !values.shows_mac_metadata;
                    });
                })
        } else {
            frame
        };
        frame
            .child(self.render_title_bar(window, cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(self.render_content(window, cx)),
            )
            .child(chrome::drop_target(
                "Open the archive, or compress the files",
                cx,
            ))
    }
}
