//! The details and the preview of the selected item.

use std::{sync::Arc, time::Duration};

use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Div, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, RenderImage, Role, SharedString, StatefulInteractiveElement as _,
    Styled as _, Task, Window,
    component::{
        ActiveTheme as _, Icon, Sizable as _, StyledExt as _,
        button::Button,
        h_flex,
        input::{Editor, EditorState},
        spinner::Spinner,
        v_flex,
    },
    div, img,
    prelude::FluentBuilder as _,
    px, relative,
};
use valise_core::{EntryId, EntryKind, Error};

use super::{ArchiveView, Loaded, list::icon};
use crate::{
    actions::ToggleDetails,
    assets::IconName,
    desktop, format,
    model::{Content, Listing, Preview, kind::viewer, preview},
    settings::Settings,
    theme::{BODY, CAPTION, content_color, scaled},
    ui::elements::{caption, equal_digits},
    work::Work,
};

pub const WIDTH: f32 = 300.;
/// The space on both sides of the text.
const PADDING: f32 = 14.;
/// The width of the names of the facts.
const LABEL_WIDTH: f32 = 82.;
/// The largest height of a picture.
const PICTURE_HEIGHT: f32 = 260.;
/// The smallest height of a text. A small window scrolls the details.
const TEXT_HEIGHT: f32 = 140.;
/// The time before the app shows that it reads a file. Most files appear sooner.
const PATIENCE: Duration = Duration::from_millis(250);
/// The permissions of Unix in the order of the bits.
const PERMISSIONS: [char; 9] = ['r', 'w', 'x', 'r', 'w', 'x', 'r', 'w', 'x'];

/// The area next to the list.
#[derive(Default)]
pub struct Details {
    /// What the area shows. A change starts a new preview.
    subject: Option<Subject>,
    preview: State,
}

/// The input of a preview.
#[derive(Clone)]
struct Subject {
    content: Arc<Loaded>,
    id: Option<EntryId>,
    has_password: bool,
}

impl PartialEq for Subject {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.content, &other.content)
            && self.id == other.id
            && self.has_password == other.has_password
    }
}

/// The preview of the selected file.
#[derive(Default)]
enum State {
    #[default]
    Empty,
    Reading {
        is_slow: bool,
        _work: Work,
        _timer: Task<()>,
    },
    Picture {
        image: Arc<RenderImage>,
        size: (u32, u32),
    },
    Text {
        editor: Entity<EditorState>,
        is_complete: bool,
    },
    NeedsPassword,
    Message(SharedString),
}

#[cfg(test)]
impl Details {
    /// Returns the visible text of a file.
    pub fn text(&self, cx: &App) -> Option<SharedString> {
        match &self.preview {
            State::Text { editor, .. } => Some(editor.read(cx).value()),
            _ => None,
        }
    }
}

impl ArchiveView {
    /// Returns the width of the area next to the list.
    pub(super) fn details_width(cx: &App) -> f32 {
        if Settings::get(cx).hides_details {
            0.
        } else {
            WIDTH
        }
    }

    pub(super) fn toggle_details(_: &ToggleDetails, _: &mut Window, cx: &mut App) {
        Settings::update(cx, |values| values.hides_details = !values.hides_details);
    }

    /// Starts the preview after a change of the selection.
    pub(super) fn update_details(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let subject = self
            .content()
            .cloned()
            .filter(|_| !Settings::get(cx).hides_details)
            .map(|content| Subject {
                content,
                id: match *self.selected() {
                    [id] => Some(id),
                    _ => None,
                },
                has_password: self.password.is_some(),
            });
        if self.details.subject == subject {
            return;
        }
        // The end of the previous state cancels its work.
        let previous = std::mem::take(&mut self.details.preview);
        if let State::Picture { image, .. } = previous {
            cx.drop_image(image, Some(window));
        }
        self.details.subject.clone_from(&subject);
        if let Some(Subject {
            content,
            id: Some(id),
            has_password,
        }) = subject
        {
            self.details.preview = self.start_preview(&content, id, has_password, window, cx);
        }
        cx.notify();
    }

    fn start_preview(
        &self,
        content: &Arc<Loaded>,
        id: EntryId,
        has_password: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> State {
        let archive = content.listing.archive().clone();
        let entry = archive.entry(id);
        if !matches!(entry.kind, EntryKind::File | EntryKind::HardLink)
            || viewer(&entry.name).is_none()
        {
            return State::Empty;
        }
        if entry.is_encrypted && !has_password {
            return State::NeedsPassword;
        }
        let password = self.password.clone();
        let (language, drawings) = (desktop::get(cx).language(), cx.svg_renderer());
        let work = Work::read(
            window,
            cx,
            move |control| {
                let (password, language) = (password.as_deref(), language.as_deref());
                preview::load(&archive, id, password, language, &drawings, control)
            },
            |_, _, _| {},
            |this, result, window, cx| {
                this.details.preview = match result {
                    Ok(preview) => State::new(preview, window, cx),
                    Err(Error::PasswordRequired | Error::WrongPassword) => State::NeedsPassword,
                    Err(error) => State::Message(format::visible(&error.to_string()).into()),
                };
                cx.notify();
            },
        );
        let timer = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PATIENCE).await;
            let _ = this.update(cx, |this, cx| {
                if let State::Reading { is_slow, .. } = &mut this.details.preview {
                    *is_slow = true;
                    cx.notify();
                }
            });
        });
        State::Reading {
            is_slow: false,
            _work: work,
            _timer: timer,
        }
    }

    pub(super) fn render_details(
        &self,
        content: &Arc<Loaded>,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        if Settings::get(cx).hides_details {
            return None;
        }
        let listing = &content.listing;
        let ids = self.selected();
        let (head, facts) = match &*ids {
            [] => (archive_head(self, listing, cx), archive_facts(listing)),
            [id] => (item_head(listing, *id, cx), item_facts(listing, *id)),
            ids => (
                head(
                    Icon::new(IconName::Files).text_color(cx.theme().muted_foreground),
                    format::count(ids.len(), "item"),
                    "Selection".to_owned(),
                    cx,
                ),
                selection_facts(listing, &self.selected_tops()),
            ),
        };
        let refusal = match &*ids {
            [id] => listing.entry(*id).refusal,
            _ => None,
        };
        let refusal = refusal.map(|reason| {
            h_flex()
                .items_start()
                .gap_1p5()
                .p_2()
                .rounded(px(6.))
                .bg(cx.theme().red.opacity(0.08))
                .text_size(CAPTION)
                .line_height(relative(1.45))
                .child(
                    Icon::new(IconName::TriangleAlert)
                        .small()
                        .text_color(cx.theme().red),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(format!("Valise does not extract this item. {reason}.")),
                )
        });
        let preview = self.render_preview(cx);
        let facts = v_flex()
            .flex_none()
            .gap_1()
            .px(px(PADDING))
            .pt_2()
            .pb_3()
            .font_features(equal_digits())
            .children(refusal)
            .children(
                facts
                    .into_iter()
                    .map(|(label, value)| fact(label, value, cx)),
            );
        Some(
            v_flex()
                .id("details")
                .role(Role::Group)
                .aria_label("Details")
                .flex_none()
                .w(px(WIDTH))
                .min_h_0()
                .overflow_y_scroll()
                .border_l_1()
                .border_color(cx.theme().border)
                .bg(cx.theme().sidebar)
                .child(head)
                .children(preview)
                .child(facts),
        )
    }

    fn render_preview(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let message = |content: AnyElement| {
            v_flex()
                .flex_none()
                .h(px(120.))
                .mx(px(PADDING))
                .items_center()
                .justify_center()
                .gap_2()
                .rounded(px(6.))
                .bg(cx.theme().muted)
                .child(content)
                .into_any_element()
        };
        Some(match &self.details.preview {
            State::Empty => return None,
            State::Reading { is_slow: false, .. } => message(div().into_any_element()),
            State::Reading { .. } => message(Spinner::new().small().into_any_element()),
            State::Message(text) if text.is_empty() => return None,
            State::Message(text) => message(
                caption(text.clone(), cx)
                    .px_3()
                    .text_center()
                    .into_any_element(),
            ),
            State::NeedsPassword => message(
                Button::new("enter-password")
                    .outline()
                    .small()
                    .icon(IconName::Lock)
                    .label("Enter the password…")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.ask_password(false, |_, _, _| {}, window, cx);
                    }))
                    .into_any_element(),
            ),
            State::Picture { image, size } => v_flex()
                .flex_none()
                .mx(px(PADDING))
                .gap_1p5()
                .items_center()
                .child(
                    img(image.clone())
                        .w(px(fit(image).0))
                        .h(px(fit(image).1))
                        .rounded(px(4.)),
                )
                .child(caption(
                    format!(
                        "{} × {} pixels",
                        format::digits(size.0 as usize),
                        format::digits(size.1 as usize)
                    ),
                    cx,
                ))
                .into_any_element(),
            State::Text {
                editor,
                is_complete,
            } => v_flex()
                .flex_1()
                .min_h(px(TEXT_HEIGHT))
                .border_y_1()
                .border_color(cx.theme().border)
                .bg(cx.theme().background)
                .child(
                    div().flex_1().min_h_0().child(
                        Editor::new(editor)
                            .readonly(true)
                            .appearance(false)
                            .h(relative(1.))
                            .aria_label("Preview")
                            .text_size(CAPTION),
                    ),
                )
                .when(!is_complete, |this| {
                    this.child(
                        caption("The preview shows only the start of the file", cx)
                            .flex_none()
                            .px(px(PADDING))
                            .py_1p5()
                            .border_t_1()
                            .border_color(cx.theme().border),
                    )
                })
                .into_any_element(),
        })
    }
}

impl State {
    fn new(preview: Preview, window: &mut Window, cx: &mut App) -> Self {
        match preview {
            Preview::Nothing(reason) => Self::Message(reason),
            Preview::Picture { image, size } => Self::Picture { image, size },
            Preview::Text {
                text,
                language,
                is_complete,
            } => Self::Text {
                editor: cx.new(|cx| {
                    EditorState::new(window, cx)
                        .language(language)
                        .line_number(false)
                        .folding(false)
                        .searchable(false)
                        .soft_wrap(true)
                        .default_value(text)
                }),
                is_complete,
            },
        }
    }
}

/// Returns the size of a picture that fits in the area. A small picture keeps its
/// size.
#[expect(clippy::cast_precision_loss, reason = "the preview is small")]
fn fit(image: &RenderImage) -> (f32, f32) {
    let size = image.size(0);
    let (width, height) = (
        i32::from(size.width).max(1) as f32,
        i32::from(size.height).max(1) as f32,
    );
    let scale = ((WIDTH - 2. * PADDING) / width)
        .min(PICTURE_HEIGHT / height)
        .min(1.);
    (width * scale, height * scale)
}

/// Shows the name and the type above the preview.
fn head(icon: Icon, name: String, kind: String, cx: &App) -> Div {
    h_flex()
        .flex_none()
        .items_start()
        .gap_2()
        .px(px(PADDING))
        .pt_3()
        .pb_2()
        .child(div().pt_0p5().child(icon.small()))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .w_full()
                        .text_size(BODY)
                        .font_semibold()
                        .line_clamp(3)
                        .child(name),
                )
                .child(caption(kind, cx)),
        )
}

fn archive_head(view: &ArchiveView, listing: &Listing, cx: &App) -> Div {
    head(
        Icon::new(IconName::Package).text_color(cx.theme().muted_foreground),
        format::name(&view.path),
        format!("{} archive", listing.archive().format()),
        cx,
    )
}

fn item_head(listing: &Listing, id: EntryId, cx: &App) -> Div {
    let color = if listing.entry(id).kind == EntryKind::Folder {
        cx.theme().muted_foreground
    } else {
        content_color(listing.content(id), cx)
    };
    head(
        Icon::new(icon(listing, id, false)).text_color(color),
        format::visible(&listing.entry(id).name),
        listing.kind(id).to_owned(),
        cx,
    )
}

type Facts = Vec<(&'static str, String)>;

fn archive_facts(listing: &Listing) -> Facts {
    let archive = listing.archive();
    let size = archive.file_size();
    let mut facts = vec![("Content", format::count(listing.files(), "file"))];
    if listing.folders() > 0 {
        facts.push(("Folders", format::digits(listing.folders())));
    }
    if let Some(bytes) = listing.bytes() {
        facts.push(("Size", format::size(bytes)));
        facts.push(("Compressed", compressed(size, Some(bytes))));
    } else {
        facts.push(("Compressed", format::size(size)));
    }
    let parts = archive.files().len();
    if parts > 1 {
        facts.push(("Parts", format::digits(parts)));
    }
    if let Some(encoding) = archive.encoding() {
        facts.push(("Names", encoding.label().to_owned()));
    }
    facts.push(("Location", format::location(archive.path())));
    facts
}

fn item_facts(listing: &Listing, id: EntryId) -> Facts {
    let entry = listing.entry(id);
    let mut facts = Vec::new();
    if entry.kind == EntryKind::Folder {
        facts.push(("Content", content_of(listing, id)));
    }
    facts.extend(entry.size.map(|size| ("Size", format::size(size))));
    let size = listing.compressed(id);
    facts.extend(size.map(|size| ("Compressed", compressed(size, entry.size))));
    facts.extend(entry.modified.map(|time| ("Modified", format::date(time))));
    let target = entry.link_target.as_deref();
    facts.extend(target.map(|target| ("Links to", format::visible(target))));
    facts.extend(entry.mode.map(|mode| ("Permissions", permissions(mode))));
    if entry.is_encrypted {
        facts.push(("Encryption", "Needs a password".to_owned()));
    }
    let path = listing.archive().entry_path(id);
    if let Some((folder, _)) = path.rsplit_once('/').filter(|_| entry.parent.is_some()) {
        facts.push(("Folder", format::visible(folder)));
    }
    facts
}

fn selection_facts(listing: &Listing, tops: &[EntryId]) -> Facts {
    let mut facts = Vec::new();
    let sum = |value: &dyn Fn(EntryId) -> Option<u64>| tops.iter().map(|id| value(*id)).sum();
    let size: Option<u64> = sum(&|id| listing.entry(id).size);
    facts.extend(size.map(|size| ("Size", format::size(size))));
    let small: Option<u64> = sum(&|id| listing.compressed(id));
    facts.extend(small.map(|small| ("Compressed", compressed(small, size))));
    for content in Content::ALL {
        let count = tops
            .iter()
            .filter(|id| {
                listing.content(**id) == content && listing.entry(**id).kind != EntryKind::Folder
            })
            .count();
        if count > 0 {
            facts.push((short_label(content), format::digits(count)));
        }
    }
    let folders = tops
        .iter()
        .filter(|id| listing.entry(**id).kind == EntryKind::Folder)
        .count();
    if folders > 0 {
        facts.push(("Folders", format::digits(folders)));
    }
    facts
}

fn short_label(content: Content) -> &'static str {
    match content {
        Content::Media => "Media",
        content => content.label(),
    }
}

/// Describes the direct content of a folder.
fn content_of(listing: &Listing, id: EntryId) -> String {
    let children = &listing.entry(id).children;
    let visible = children
        .iter()
        .filter(|id| !listing.is_metadata(**id))
        .count();
    format::count(visible, "item")
}

/// Returns a size in the archive with its share, such as "3.1 MB (25%)".
fn compressed(size: u64, original: Option<u64>) -> String {
    let share = original.and_then(|original| format::ratio(size, original));
    match share {
        Some(share) => format!("{} ({share})", format::size(size)),
        None => format::size(size),
    }
}

/// Returns the permissions as in the command `ls`.
fn permissions(mode: u16) -> String {
    PERMISSIONS
        .into_iter()
        .enumerate()
        .map(|(index, letter)| {
            let has_bit = mode & (0o400 >> index) != 0;
            if has_bit { letter } else { '-' }
        })
        .collect()
}

fn fact(label: &'static str, value: String, cx: &App) -> impl IntoElement + use<> {
    h_flex()
        .w_full()
        .items_start()
        .text_size(CAPTION)
        .line_height(relative(1.45))
        .child(
            div()
                .flex_none()
                .w(scaled(LABEL_WIDTH))
                .text_color(cx.theme().muted_foreground)
                .child(label),
        )
        .child(div().flex_1().min_w_0().line_clamp(3).child(value))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_permissions_have_letters() {
        assert_eq!(permissions(0o755), "rwxr-xr-x");
        assert_eq!(permissions(0o640), "rw-r-----");
    }

    #[test]
    fn the_compressed_size_has_a_share() {
        assert_eq!(compressed(25_000, Some(100_000)), "25 KB (25%)");
        assert_eq!(compressed(25_000, None), "25 KB");
        assert_eq!(compressed(0, Some(0)), "0 bytes");
    }
}
