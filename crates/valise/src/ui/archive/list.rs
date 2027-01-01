//! The items of the archive as a tree.

use std::{ops::Range, sync::Arc};

use gpui_kit::{
    Action, AnyElement, App, ClickEvent, Context, Div, InteractiveElement as _, IntoElement,
    KeyDownEvent, Keystroke, MouseButton, ParentElement as _, Role, ScrollStrategy, SharedString,
    Stateful, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
    component::{
        ActiveTheme as _, Icon, Sizable as _, StyledExt as _, h_flex,
        kbd::Kbd,
        menu::{ContextMenuExt as _, PopupMenuItem},
        scroll::Scrollbar,
        tooltip::Tooltip,
        v_flex,
    },
    div,
    prelude::FluentBuilder as _,
    px, transparent_white, uniform_list,
};
use valise_core::{EntryId, EntryKind, Refusal};

use super::{ArchiveView, Loaded, drag::DraggedItems};
use crate::{
    actions::{
        AddFiles, Collapse, Expand, ExtendNext, ExtendPrevious, Extract, ExtractTo, LIST_CONTEXT,
        RemoveItems, RenameItem, RevertItems, SelectAllRows, SelectFirst, SelectLast, SelectNext,
        SelectNone, SelectPrevious, WINDOW_CONTEXT, dispatch,
    },
    assets::IconName,
    format,
    model::{Column, Content, Listing, Row},
    theme::{BODY, CAPTION, content_color, scaled, text_scale},
    ui::elements::{button_caption, empty, equal_digits, shortcut},
};

const ROW_HEIGHT: f32 = 28.;
const HEAD_HEIGHT: f32 = 28.;
/// The distance between the levels of the tree.
const INDENT: f32 = 16.;
/// The width of the triangle that opens a folder.
const TRIANGLE: f32 = 16.;
/// The space on both sides of the rows.
const PADDING: f32 = 12.;
/// The name of the key that extracts the items.
const RETURN: &str = "enter";
/// The state of an encrypted item.
pub(super) const NEEDS_PASSWORD: &str = "Needs a password";
/// The smallest useful width of the names.
const NAME_WIDTH: f32 = 200.;

/// The columns next to the name. A narrow window hides the last ones first.
const BY_IMPORTANCE: [Column; 4] = [
    Column::Size,
    Column::Modified,
    Column::Kind,
    Column::Compressed,
];

/// Returns the width of a column for [`scaled`].
fn width(column: Column) -> f32 {
    match column {
        Column::Name => NAME_WIDTH,
        Column::Size => 80.,
        Column::Compressed => 92.,
        Column::Modified => 96.,
        Column::Kind => 112.,
    }
}

/// Returns the height of a list with a number of visible rows for [`scaled`].
pub(super) fn height(rows: f32) -> f32 {
    HEAD_HEIGHT + rows * ROW_HEIGHT
}

/// Returns the columns that fit next to the name, in the order of the window.
fn columns(available: f32, has_compressed: bool) -> Vec<Column> {
    let mut rest = available - NAME_WIDTH - 2. * PADDING;
    let mut columns: Vec<Column> = Vec::new();
    for column in BY_IMPORTANCE {
        if column == Column::Compressed && !has_compressed {
            continue;
        }
        rest -= width(column);
        if rest < 0. {
            break;
        }
        columns.push(column);
    }
    columns.sort_by_key(|column| *column as usize);
    columns
}

/// Returns the icon of an item.
pub fn icon(listing: &Listing, id: EntryId, is_open: bool) -> IconName {
    match listing.entry(id).kind {
        EntryKind::Folder if is_open => return IconName::FolderOpen,
        EntryKind::Folder => return IconName::Folder,
        EntryKind::Symlink | EntryKind::HardLink => return IconName::Link,
        EntryKind::File | EntryKind::Copy | EntryKind::Special => {}
    }
    match (listing.content(id), listing.kind(id)) {
        (Content::Media, "Video") => IconName::Film,
        (Content::Media, "Sound") => IconName::Music,
        (Content::Media, _) => IconName::Image,
        (Content::Documents, _) => IconName::FileText,
        (Content::Programs, _) => IconName::FileCode,
        (Content::Data, _) => IconName::Database,
        (Content::Other, _) => IconName::File,
    }
}

impl ArchiveView {
    /// Shows the items in rows with columns.
    ///
    /// The component `DataTable` does not tell VoiceOver the level of a row, and the
    /// component `Tree` has no columns.
    pub(super) fn render_list(
        &self,
        content: &Arc<Loaded>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let listing = &content.listing;
        if self.list.rows.is_empty() {
            let placeholder = if self.is_searching(cx) {
                let query = self.search.read(cx).value();
                let explanation = format!("No name contains “{}”", query.trim());
                let title = "No item has this name";
                empty(IconName::Search, title, Some(explanation.into()))
            } else {
                empty(IconName::File, "The archive is empty", None)
            };
            return div()
                .flex_1()
                .min_w_0()
                .child(placeholder)
                .into_any_element();
        }
        let has_compressed = listing
            .archive()
            .roots()
            .iter()
            .any(|id| listing.compressed(*id).is_some());
        let available = f32::from(window.viewport_size().width) - Self::details_width(cx);
        // Larger text needs wider columns.
        let columns = columns(available / text_scale(cx), has_compressed);
        let count = self.list.rows.len();
        let content = content.clone();
        let rows = {
            let columns = columns.clone();
            cx.processor(move |this, range: Range<usize>, _, cx| {
                range
                    .map(|index| this.render_row(index, &content, &columns, cx))
                    .collect::<Vec<_>>()
            })
        };
        v_flex()
            .flex_1()
            .min_w_0()
            .child(self.render_head(&columns, cx))
            .child(
                Self::add_commands(div().id("items"), cx)
                    .test_support()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .track_focus(&self.list.focus)
                    .key_context(LIST_CONTEXT)
                    .role(Role::List)
                    .aria_label("Items of the archive")
                    .on_key_down(extract_on_return)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            // A row stops the event, so the click was next to the rows.
                            this.list.focus.focus(window, cx);
                            this.select(super::Selection::clear, cx);
                        }),
                    )
                    .child(
                        uniform_list("rows", count, rows)
                            .size_full()
                            .track_scroll(&self.list.scroll),
                    )
                    .child(Scrollbar::vertical(&self.list.scroll)),
            )
            .into_any_element()
    }

    fn add_commands(list: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        list.on_action(cx.listener(|this, _: &SelectNext, _, cx| this.step(1, false, cx)))
            .on_action(cx.listener(|this, _: &SelectPrevious, _, cx| this.step(-1, false, cx)))
            .on_action(cx.listener(|this, _: &ExtendNext, _, cx| this.step(1, true, cx)))
            .on_action(cx.listener(|this, _: &ExtendPrevious, _, cx| this.step(-1, true, cx)))
            .on_action(cx.listener(|this, _: &SelectFirst, _, cx| {
                this.step(isize::MIN, false, cx);
            }))
            .on_action(cx.listener(|this, _: &SelectLast, _, cx| {
                this.step(isize::MAX, false, cx);
            }))
            .on_action(cx.listener(|this, _: &SelectAllRows, _, cx| {
                let order = this.list.order.clone();
                this.select(|selection| selection.select_all(&order), cx);
            }))
            .on_action(cx.listener(|this, _: &SelectNone, _, cx| {
                this.select(super::Selection::clear, cx);
            }))
            .on_action(cx.listener(|this, _: &Expand, _, cx| this.expand(cx)))
            .on_action(cx.listener(|this, _: &Collapse, _, cx| this.collapse(cx)))
    }

    /// Changes the selection.
    pub(super) fn select(
        &mut self,
        change: impl FnOnce(&mut super::Selection<EntryId>),
        cx: &mut Context<Self>,
    ) {
        change(&mut self.list.selection);
        cx.notify();
    }

    fn step(&mut self, distance: isize, extends: bool, cx: &mut Context<Self>) {
        let order = self.list.order.clone();
        self.select(|selection| selection.step(distance, extends, &order), cx);
        self.scroll_to_cursor();
    }

    /// Moves the focus from the window to the list, and selects a row. The arrow keys of
    /// all other elements keep their meaning.
    pub(super) fn step_from_window(
        &mut self,
        distance: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.focus.is_focused(window) && !self.list.rows.is_empty() {
            self.list.focus.focus(window, cx);
            self.step(distance, false, cx);
        } else {
            cx.propagate();
        }
    }

    fn scroll_to_cursor(&self) {
        if let Some(position) = self.cursor_position() {
            self.list
                .scroll
                .scroll_to_item(position, ScrollStrategy::Nearest);
        }
    }

    fn cursor_position(&self) -> Option<usize> {
        let cursor = self.list.selection.cursor()?;
        self.list.order.iter().position(|id| id == cursor)
    }

    fn expand(&mut self, cx: &mut Context<Self>) {
        let Some((id, listing)) = self.list.selection.cursor().copied().zip(self.listing()) else {
            return;
        };
        if listing.entry(id).children.is_empty() || self.is_searching(cx) {
            return;
        }
        if self.list.open.insert(id) {
            self.update_rows(cx);
        } else {
            self.step(1, false, cx);
        }
    }

    fn collapse(&mut self, cx: &mut Context<Self>) {
        let Some((id, listing)) = self.list.selection.cursor().copied().zip(self.listing()) else {
            return;
        };
        let parent = listing.entry(id).parent;
        if self.is_searching(cx) {
            return;
        }
        if self.list.open.remove(&id) {
            self.update_rows(cx);
        } else if let Some(parent) = parent {
            self.select(|selection| selection.select(parent), cx);
            self.scroll_to_cursor();
        }
    }

    fn toggle(&mut self, id: EntryId, cx: &mut Context<Self>) {
        if !self.list.open.remove(&id) {
            self.list.open.insert(id);
        }
        self.update_rows(cx);
    }

    fn click(
        &mut self,
        id: EntryId,
        event: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.list.focus.focus(window, cx);
        let is_folder = self
            .listing()
            .is_some_and(|listing| !listing.entry(id).children.is_empty());
        if event.click_count() == 2 && is_folder && !self.is_searching(cx) {
            self.toggle(id, cx);
            return;
        }
        let order = self.list.order.clone();
        let modifiers = event.modifiers();
        self.select(|selection| selection.click(id, modifiers, &order), cx);
    }

    fn render_head(&self, columns: &[Column], cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme();
        let head = h_flex()
            .flex_none()
            .h(scaled(HEAD_HEIGHT))
            .px(px(PADDING))
            .border_b_1()
            .border_color(theme.border)
            .text_size(CAPTION)
            .text_color(theme.muted_foreground);
        let all = std::iter::once(Column::Name).chain(columns.iter().copied());
        head.children(all.map(|column| self.render_column_head(column, cx)))
    }

    fn render_column_head(
        &self,
        column: Column,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let sort = self.list.sort;
        let is_sorted = sort.column == column;
        let is_right = matches!(column, Column::Size | Column::Compressed);
        let theme = cx.theme();
        cell(column)
            .id(column.label())
            .h_full()
            .items_center()
            .gap_0p5()
            .when(is_right, |this| this.justify_end())
            .role(Role::Button)
            .aria_label(format!("Sort by {}", column.label().to_lowercase()))
            .hover(|this| this.text_color(theme.foreground))
            .when(is_sorted, |this| {
                this.font_medium().text_color(theme.foreground)
            })
            .child(column.label())
            .when(is_sorted, |this| {
                let icon = if sort.is_descending {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronUp
                };
                this.child(Icon::new(icon).xsmall())
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.list.sort = this.list.sort.click(column);
                this.update_rows(cx);
            }))
    }

    fn render_row(
        &self,
        index: usize,
        content: &Arc<Loaded>,
        columns: &[Column],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Row { id, depth } = self.list.rows[index];
        let listing = &content.listing;
        let entry = listing.entry(id);
        let is_selected = self.list.selection.contains(&id);
        let is_open = self.list.open.contains(&id);
        let is_searching = self.is_searching(cx);
        let changes = self.edit.changes.as_ref();
        let is_removed = changes.is_some_and(|changes| changes.is_removed(id));
        let new_name = changes.and_then(|changes| changes.new_name(id));
        let theme = cx.theme();
        let text = if listing.is_metadata(id) || entry.refusal.is_some() || is_removed {
            theme.muted_foreground
        } else {
            theme.foreground
        };
        let icon_color = if entry.kind == EntryKind::Folder || listing.is_metadata(id) {
            theme.muted_foreground
        } else {
            content_color(listing.content(id), cx)
        };
        let has_children = !entry.children.is_empty() && !is_searching;
        let triangle = div()
            .id(("triangle", id.index()))
            .flex_none()
            .w(px(TRIANGLE))
            .flex()
            .items_center()
            .when(has_children, |this| {
                let icon = if is_open {
                    IconName::ChevronDown
                } else {
                    IconName::ChevronRight
                };
                this.child(Icon::new(icon).xsmall().text_color(theme.muted_foreground))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.toggle(id, cx);
                    }))
            });
        #[expect(clippy::cast_precision_loss, reason = "a tree is not that deep")]
        let indent = depth as f32 * INDENT;
        let folder = is_searching.then(|| {
            let path = listing.archive().entry_path(id);
            let folder = path
                .rsplit_once('/')
                .map(|(folder, _)| format::visible(folder));
            folder.unwrap_or_default()
        });
        let visible_name = format::visible(new_name.unwrap_or(&entry.name));
        let change = if is_removed {
            Some("removed".to_owned())
        } else {
            new_name.map(|_| format!("was {}", format::visible(&entry.name)))
        };
        let description = describe(
            content,
            id,
            has_children.then_some(is_open),
            change.as_deref(),
            folder.as_deref(),
            columns,
        );
        let name = cell(Column::Name)
            .items_center()
            .pl(px(indent))
            .gap_1p5()
            .when(!is_searching, |this| this.child(triangle))
            .child(
                Icon::new(icon(listing, id, is_open && has_children))
                    .small()
                    .text_color(icon_color),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .when(is_removed, |this| this.line_through())
                    .child(SharedString::from(visible_name.clone())),
            )
            .children(change.map(|change| button_caption(change, cx).min_w_0().truncate()))
            .when(entry.is_encrypted, |this| {
                this.child(
                    Icon::new(IconName::Lock)
                        .xsmall()
                        .text_color(theme.muted_foreground),
                )
            })
            .children(entry.refusal.map(|reason| refusal_mark(id, reason, cx)))
            .children(
                folder.map(|folder| button_caption(folder, cx).flex_1().min_w_0().truncate()),
            );
        let is_changed = is_removed || new_name.is_some();
        let (dragging, leaving) = (cx.entity(), cx.entity());
        h_flex()
            .id(("item", id.index()))
            .test_support()
            .role(Role::ListItem)
            .aria_label(visible_name)
            .aria_description(description)
            .aria_selected(is_selected)
            .h(scaled(ROW_HEIGHT))
            .w_full()
            .px(px(PADDING))
            .text_size(BODY)
            .font_features(equal_digits())
            .text_color(text)
            .map(|this| {
                if is_selected {
                    this.bg(theme.list_active)
                } else {
                    this.hover(|this| this.bg(theme.list_hover))
                }
            })
            .child(name)
            .children(
                columns
                    .iter()
                    .map(|column| render_value(*column, id, content, cx)),
            )
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _, window, cx| {
                    this.list.focus.focus(window, cx);
                    this.select(|selection| selection.select_for_menu(id), cx);
                }),
            )
            .on_click(cx.listener(move |this, event, window, cx| {
                this.click(id, event, window, cx);
            }))
            .on_drag(DraggedItems, move |_, pointer, _, cx| {
                dragging.update(cx, |this, cx| this.start_drag(id, pointer, cx))
            })
            .external_drag_payload(move |_: &DraggedItems, window, cx| {
                // macOS continues the drag with files that do not exist yet. The payload
                // of the library would need their paths now.
                cx.stop_active_drag(window);
                leaving.update(cx, |this, cx| this.drag_out(window, cx));
                None
            })
            .context_menu(move |menu, window, _| {
                let window_key = |action: &dyn Action| shortcut(action, WINDOW_CONTEXT, window);
                let list_key = |action: &dyn Action| shortcut(action, LIST_CONTEXT, window);
                // The binding of "Extract" belongs to the window. The list handles Return itself.
                let extract_key = Keystroke {
                    key: RETURN.to_owned(),
                    ..Keystroke::default()
                };
                let menu = menu
                    .item(menu_item("Extract", Some(extract_key), Extract))
                    .item(menu_item("Extract to…", window_key(&ExtractTo), ExtractTo))
                    .separator()
                    .item(menu_item("Add files…", window_key(&AddFiles), AddFiles));
                if is_changed {
                    let key = list_key(&RevertItems);
                    menu.item(menu_item("Take back the change", key, RevertItems))
                } else {
                    menu
                }
                .when(!is_removed, |menu| {
                    let remove = "Remove from the archive";
                    menu.item(menu_item("Rename…", list_key(&RenameItem), RenameItem))
                        .item(menu_item(remove, list_key(&RemoveItems), RemoveItems))
                })
            })
            .into_any_element()
    }
}

/// Extracts the items on the first press of Return. A held key can come from another place,
/// such as the search field or the menu of a row.
fn extract_on_return(event: &KeyDownEvent, window: &mut Window, cx: &mut App) {
    let Keystroke { key, modifiers, .. } = &event.keystroke;
    if key != RETURN || modifiers.modified() {
        return;
    }
    cx.stop_propagation();
    if !event.is_held {
        window.dispatch_action(Box::new(Extract), cx);
    }
}

/// Returns a command for the menu of a row.
///
/// The library shows the key of a command, but VoiceOver does not read the key. The
/// element has the same layout, and the name contains the key.
fn menu_item(
    label: &'static str,
    key: Option<Keystroke>,
    action: impl Action + Clone,
) -> PopupMenuItem {
    let name = key.as_ref().map_or_else(
        || label.to_owned(),
        |key| format!("{label}, {}", Kbd::format(key)),
    );
    PopupMenuItem::element(move |_, _| {
        let key = key.clone().map(|key| {
            Kbd::new(key)
                .p_0()
                .flex_nowrap()
                .border_0()
                .bg(transparent_white())
        });
        h_flex()
            .flex_1()
            .gap_3()
            .justify_between()
            .child(label)
            .children(key)
    })
    .accessibility_label(name)
    .on_click(dispatch(action))
}

/// Returns the empty area of a column.
fn cell(column: Column) -> Div {
    let cell = div().flex();
    if column == Column::Name {
        cell.flex_1().min_w_0()
    } else {
        cell.flex_none().w(scaled(width(column))).pl_3()
    }
}

/// Returns the text that VoiceOver reads after the name of a row. The states are first, and
/// the values of the visible columns follow.
fn describe(
    content: &Loaded,
    id: EntryId,
    is_open: Option<bool>,
    change: Option<&str>,
    folder: Option<&str>,
    columns: &[Column],
) -> String {
    let listing = &content.listing;
    let entry = listing.entry(id);
    let state = is_open.map(|is_open| if is_open { "Expanded" } else { "Collapsed" });
    let states = state.into_iter().chain(change);
    let mut parts: Vec<String> = states.map(ToOwned::to_owned).collect();
    parts.push(listing.kind(id).to_owned());
    parts.extend(folder.filter(|it| !it.is_empty()).map(ToOwned::to_owned));
    let others = columns.iter().filter(|column| **column != Column::Kind);
    parts.extend(others.filter_map(|column| {
        let value = value(*column, id, listing)?;
        Some(match column {
            Column::Compressed => format!("{value} compressed"),
            _ => value,
        })
    }));
    if entry.is_encrypted {
        parts.push(NEEDS_PASSWORD.to_owned());
    }
    parts.extend(entry.refusal.map(refusal_text));
    parts.join(", ")
}

/// Tells why Valise does not extract an item.
pub(super) fn refusal_text(reason: Refusal) -> String {
    format!("Valise does not extract this item. {reason}.")
}

/// Marks an item that Valise does not extract. The description of the row has the reason.
fn refusal_mark(id: EntryId, reason: Refusal, cx: &App) -> impl IntoElement + use<> {
    let text = refusal_text(reason);
    div()
        .id(("refusal", id.index()))
        .flex_none()
        .child(
            Icon::new(IconName::TriangleAlert)
                .small()
                .text_color(cx.theme().red),
        )
        .tooltip(move |window, cx| Tooltip::new(text.clone()).build(window, cx))
}

/// Returns the text of an item in a column.
fn value(column: Column, id: EntryId, listing: &Listing) -> Option<String> {
    let entry = listing.entry(id);
    match column {
        Column::Name => unreachable!("the name has its own cell"),
        Column::Size => entry.size.map(format::size),
        Column::Compressed => listing.compressed(id).map(format::size),
        Column::Modified => entry.modified.map(format::day),
        Column::Kind => Some(listing.kind(id).to_owned()),
    }
}

fn render_value(column: Column, id: EntryId, content: &Loaded, cx: &App) -> Div {
    let is_number = matches!(column, Column::Size | Column::Compressed);
    let text = value(column, id, &content.listing);
    cell(column)
        .when(is_number, |this| this.justify_end())
        .text_color(cx.theme().muted_foreground)
        .child(div().min_w_0().truncate().child(text.unwrap_or_default()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_narrow_window_has_fewer_columns() {
        use Column::{Compressed, Kind, Modified, Size};
        assert_eq!(columns(310., true), [Size]);
        assert_eq!(columns(580., true), [Size, Modified, Kind]);
        assert_eq!(columns(610., true), [Size, Compressed, Modified, Kind]);
        assert_eq!(columns(600., false), [Size, Modified, Kind]);
        assert_eq!(columns(0., false), []);
    }
}
