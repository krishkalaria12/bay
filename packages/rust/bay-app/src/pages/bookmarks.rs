//! bay://bookmarks (components/pages/BookmarksPage.tsx): the folder tree beside the open folder's rows, or every match
//! for a search. Rows are picked as in Finder, dragged to reorder or into folders, opened, and removed with Undo.

use std::rc::Rc;
use std::time::Duration;

use bay_runtime::bookmarks_page::{
    Drop, DropOver, apply_drop, bookmark_space_id, dragged, drop_for, expanded_for, folder_rows,
    list_ids, path_label, select,
};
use bay_runtime::history_page::host_label;
use bay_runtime::open::{
    FOLDER_CONFIRM_OVER, FolderMode, OpenMode, folder_urls, open_folder, open_mode_for,
};
use bay_state::store::BookmarkNode;
use bay_theme::Theme;
use bay_theme::form::form_colors;
use bay_widgets::text_input::{TextChanged, TextInput};
use bay_widgets::{Icon, ListItem, MenuItem, color, virtual_list};
use gpui::{
    AnyElement, App, AppContext, Context, DragMoveEvent, Entity, FocusHandle, InteractiveElement,
    IntoElement, KeyDownEvent, MouseButton, ParentElement, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement, Styled, Window, div, img, prelude::FluentBuilder, px,
};

use super::{
    button, empty_state, empty_state_sized, open_from_page, page_header, page_theme, search_box,
};
use crate::app::{Shell, update_store};
use crate::prompts::{ConfirmOptions, change_store, when_confirmed};

const ROW: f32 = 36.;
const TREE_ROW: f32 = 28.;
const TREE_WIDTH: f32 = 230.;
const LIST_PAD: f32 = 6.;
const TREE_PAD: f32 = 4.;
const UNDO_FOR: Duration = Duration::from_secs(8);

/// The rows a drag holds.
#[derive(Clone)]
pub struct BookmarkDrag {
    ids: Vec<String>,
}

/// What a drag shows under the pointer: nothing, the row itself slides (BookmarksPage.tsx's row dy).
struct NoGhost;

impl Render for NoGhost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

pub struct BookmarksPage {
    shell: Entity<Shell>,
    window_id: String,
    search: Entity<TextInput>,
    /// The folder shown; the bar until one is picked.
    folder: Option<String>,
    expanded: Option<std::collections::HashSet<String>>,
    selected: Vec<String>,
    anchor: Option<String>,
    /// What the last list showed, to drop picks when it changes.
    shown: (Option<String>, String),
    drop: Option<Drop>,
    /// The removal Undo puts back, the count it says, and which toast it is (a newer one replaces it).
    undo: Option<(String, usize, u64)>,
    toasts: u64,
    focus: FocusHandle,
    scroll: ScrollHandle,
    tree_scroll: ScrollHandle,
    /// The row pressed, where, and once it's dragged how far it has slid.
    slide: Option<(String, gpui::Pixels, Option<f32>)>,
}

impl BookmarksPage {
    pub fn new(
        shell: Entity<Shell>,
        window_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search = cx.new(|cx| TextInput::new("Search bookmarks", cx));
        cx.subscribe_in(&search, window, |_, _, _: &TextChanged, _, cx| cx.notify())
            .detach();
        cx.observe_in(&shell, window, |_, _, _, cx| cx.notify())
            .detach();
        Self {
            shell,
            window_id: window_id.to_owned(),
            search,
            folder: None,
            expanded: None,
            selected: Vec::new(),
            anchor: None,
            shown: (None, String::new()),
            drop: None,
            undo: None,
            toasts: 0,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            tree_scroll: ScrollHandle::new(),
            slide: None,
        }
    }

    fn space(&self, cx: &App) -> String {
        bookmark_space_id(&self.shell.read(cx).store, &self.window_id)
    }

    fn open_folder_view(&mut self, id: &str, cx: &mut Context<Self>) {
        self.search.update(cx, |field, cx| field.set_text("", cx));
        self.folder = Some(id.to_owned());
        let b = &self.shell.read(cx).store;
        if let Some(expanded) = &mut self.expanded {
            expanded.extend(
                b.bookmarks
                    .ancestors(id)
                    .into_iter()
                    .map(|a| a.id().to_owned()),
            );
        }
        cx.notify();
    }

    fn remove(&mut self, ids: Vec<String>, cx: &mut Context<Self>) {
        if ids.is_empty() {
            return;
        }
        self.selected.clear();
        let space = self.space(cx);
        let mut undo = None;
        update_store(&self.shell, cx, |b| {
            undo = b.remove_bookmarks_with_undo(&space, &ids)
        });
        let Some(undo_id) = undo else {
            return;
        };
        let count = self
            .shell
            .read(cx)
            .store
            .bookmark_undo
            .iter()
            .find(|u| u.id == undo_id)
            .map_or(0, |u| u.removed.places.len());
        self.toasts += 1;
        let toast = self.toasts;
        self.undo = Some((undo_id, count, toast));
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(UNDO_FOR).await;
            let _ = this.update(cx, |this, cx| {
                if this.undo.as_ref().is_some_and(|u| u.2 == toast) {
                    this.undo = None;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn undo_remove(&mut self, cx: &mut Context<Self>) {
        if let Some((id, _, _)) = self.undo.take() {
            update_store(&self.shell, cx, |b| b.restore_removed_bookmarks(&id));
        }
        cx.notify();
    }

    /// Open All (openFolder), asking first for a big folder.
    fn open_all(&mut self, folder: &str, mode: FolderMode, cx: &mut Context<Self>) {
        let count = folder_urls(&self.shell.read(cx).store, folder).len();
        let (folder, w) = (folder.to_owned(), self.window_id.clone());
        let options = ConfirmOptions::new(
            &format!("Open {count} tabs?"),
            "This folder has a lot of bookmarks.",
            "Open All",
        )
        .within(&w);
        let open = move |b: &mut bay_state::Browser| open_folder(b, &folder, Some(&w), mode);
        if count > FOLDER_CONFIRM_OVER {
            when_confirmed(options, cx, move |cx| change_store(cx, open));
        } else {
            update_store(&self.shell, cx, open);
        }
    }

    /// Opens the bookmark sheet: on a bookmark or folder, or to add one into the folder shown (editBookmark).
    fn edit(&mut self, id: Option<&str>, folder: bool, cx: &mut Context<Self>) {
        let space = self.space(cx);
        let parent = self.folder.clone();
        let w = self.window_id.clone();
        self.shell.update(cx, |shell, cx| {
            let request = bay_runtime::bookmark_dialog::edit_bookmark(
                &shell.store,
                id,
                Some(&w),
                Some(&space),
                parent.as_deref(),
                folder,
            );
            if request.is_some() {
                shell.bookmark_dialog = request;
                cx.notify();
            }
        });
    }

    /// The ⋯ in the header (addMenu).
    fn organize_menu(&mut self, cx: &mut Context<Self>) {
        let items = [
            MenuItem::action("bookmark", "Add New Bookmark…"),
            MenuItem::action("folder", "Add New Folder…"),
            MenuItem::separator(),
            MenuItem::action("import", "Import Bookmarks…"),
        ];
        let Some(origin) =
            crate::platform::menus::MenuParent::for_browser(self.shell.read(cx), &self.window_id)
        else {
            return;
        };
        let this = cx.weak_entity();
        let space = self.space(cx);
        let folder = self.folder.clone();
        origin.show(items.into(), cx, move |answer, cx| {
            let Ok(choice) = answer else { return };
            let _ = this.update(cx, |this, cx| {
                if this.space(cx) != space || this.folder != folder {
                    return;
                };
                match choice.as_deref() {
                    Some("bookmark") => this.edit(None, false, cx),
                    Some("folder") => this.edit(None, true, cx),
                    Some("import") => crate::import::open(None, cx),
                    _ => {}
                }
            });
        });
    }

    /// A row's menu (BookmarkRow menu).
    fn row_menu(&mut self, id: &str, ids: &[String], searching: bool, cx: &mut Context<Self>) {
        if !self.selected.iter().any(|s| s == id) {
            select(ids, &mut self.selected, &mut self.anchor, id, false, false);
            cx.notify();
        }
        let Some(node) = self.shell.read(cx).store.bookmarks.nodes.get(id).cloned() else {
            return;
        };
        let mut items = match &node {
            BookmarkNode::Url { .. } => vec![
                MenuItem::action("tab", "Open in New Tab"),
                MenuItem::action("window", "Open in New Window"),
                MenuItem::action("incognito", "Open in Incognito Window"),
                MenuItem::action("split", "Open in Split View"),
                MenuItem::separator(),
                MenuItem::action("edit", "Edit…"),
                MenuItem::action("copy", "Copy Link"),
            ],
            BookmarkNode::Folder { .. } => {
                let count = folder_urls(&self.shell.read(cx).store, id).len();
                vec![
                    MenuItem::action("openAll", format!("Open All ({count})")),
                    MenuItem::action("openAllWindow", "Open All in New Window"),
                    MenuItem::separator(),
                    MenuItem::action("edit", "Rename…"),
                ]
            }
        };
        if searching {
            items.push(MenuItem::action("show", "Show in Folder"));
        }
        items.push(MenuItem::separator());
        items.push(MenuItem::action("delete", "Delete"));
        let url = match &node {
            BookmarkNode::Url { url, .. } => Some(url.clone()),
            BookmarkNode::Folder { .. } => None,
        };
        let Some(origin) =
            crate::platform::menus::MenuParent::for_browser(self.shell.read(cx), &self.window_id)
        else {
            return;
        };
        let this = cx.weak_entity();
        let space = self.space(cx);
        let folder = self.folder.clone();
        let id = id.to_owned();
        let selected = self.selected.clone();
        origin.show(items, cx, move |answer, cx| {
            let Ok(choice) = answer else { return };
            let _ = this.update(cx, |this, cx| {
                if this.space(cx) != space || this.folder != folder {
                    return;
                };
                let id = id.as_str();
                let Some(node) = this.shell.read(cx).store.bookmarks.nodes.get(id).cloned() else {
                    return;
                };
                let open = |mode| url.as_ref().map(|url| (url.clone(), mode));
                let opening = match choice.as_deref() {
                    Some("tab") => open(OpenMode::Foreground),
                    Some("window") => open(OpenMode::Window),
                    Some("incognito") => open(OpenMode::Incognito),
                    Some("split") => open(OpenMode::Split),
                    Some("copy") => {
                        if let Some(url) = &url {
                            bay_widgets::copy_text(&bay_core::input::clean::clean_url(url), cx);
                        }
                        None
                    }
                    Some("edit") => {
                        this.edit(Some(id), false, cx);
                        None
                    }
                    Some("openAll") => {
                        this.open_all(id, FolderMode::Tabs, cx);
                        None
                    }
                    Some("openAllWindow") => {
                        this.open_all(id, FolderMode::Window, cx);
                        None
                    }
                    Some("show") => {
                        if let Some(parent) = node.parent_id() {
                            let parent = parent.to_owned();
                            this.open_folder_view(&parent, cx);
                        }
                        None
                    }
                    Some("delete") => {
                        let ids = if selected.iter().any(|s| s == id) {
                            selected.clone()
                        } else {
                            vec![id.to_owned()]
                        };
                        this.remove(ids, cx);
                        None
                    }
                    _ => None,
                };
                if let Some((url, mode)) = opening {
                    open_from_page(&this.shell, &this.window_id, &url, mode, cx);
                }
            });
        });
    }

    fn key_down(&mut self, event: &KeyDownEvent, ids: &[String], cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        if key == "backspace" || key == "delete" {
            let picked = self.selected.clone();
            self.remove(picked, cx);
        } else if key == "a" && event.keystroke.modifiers.platform {
            self.selected = ids.to_vec();
            cx.notify();
        }
    }

    /// Where a drag over the rows lands, from the pointer's place in the list.
    fn drag_over_list(
        &mut self,
        event: &DragMoveEvent<BookmarkDrag>,
        ids: &[String],
        folders: &[bool],
        cx: &mut Context<Self>,
    ) {
        let pos = event.event.position;
        let next = if event.bounds.contains(&pos) {
            let y = f32::from(pos.y - event.bounds.top())
                - f32::from(self.scroll.offset().y)
                - LIST_PAD;
            let at = (y / ROW).floor().max(0.) as usize;
            let searching = !self.search.read(cx).text().trim().is_empty();
            let moving = event.drag(cx).ids.clone();
            let over = match ids.get(at) {
                Some(id) => DropOver::Row {
                    id: id.clone(),
                    index: at,
                    folder: folders.get(at).copied().unwrap_or(false),
                    fraction: (y - at as f32 * ROW) / ROW,
                },
                // Below the last row: after it.
                None => match ids.last() {
                    Some(last) => DropOver::Row {
                        id: last.clone(),
                        index: ids.len() - 1,
                        folder: false,
                        fraction: 1.,
                    },
                    None => return self.set_drop(None, cx),
                },
            };
            drop_for(&over, &moving, self.folder.as_deref(), searching)
        } else {
            None
        };
        if event.bounds.contains(&pos)
            || self
                .drop
                .as_ref()
                .is_some_and(|d| matches!(d, Drop::At { .. }))
        {
            self.set_drop(next, cx);
        }
    }

    fn drag_over_tree(
        &mut self,
        event: &DragMoveEvent<BookmarkDrag>,
        rows: &[String],
        cx: &mut Context<Self>,
    ) {
        let pos = event.event.position;
        if !event.bounds.contains(&pos) {
            return;
        }
        let y = f32::from(pos.y - event.bounds.top())
            - f32::from(self.tree_scroll.offset().y)
            - TREE_PAD;
        let next = rows
            .get((y / TREE_ROW).floor().max(0.) as usize)
            .and_then(|id| {
                let moving = event.drag(cx).ids.clone();
                drop_for(
                    &DropOver::Folder(id.clone()),
                    &moving,
                    self.folder.as_deref(),
                    false,
                )
            });
        self.set_drop(next, cx);
    }

    fn set_drop(&mut self, drop: Option<Drop>, cx: &mut Context<Self>) {
        if self.drop != drop {
            self.drop = drop;
            cx.notify();
        }
    }

    fn dropped(&mut self, drag: &BookmarkDrag, ids: &[String], cx: &mut Context<Self>) {
        self.slide = None;
        if let Some(drop) = self.drop.take() {
            let (moving, ids) = (drag.ids.clone(), ids.to_vec());
            update_store(&self.shell, cx, |b| apply_drop(b, &drop, &moving, &ids));
        }
        cx.notify();
    }
}

impl Render for BookmarksPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = page_theme(&self.shell, &self.window_id, window, cx);
        self.search.update(cx, |field, cx| {
            field.style(color(&theme.text_tertiary).into(), 13., cx);
            field.set_metrics(16., 0., cx);
            field.set_ink(
                color(&theme.text_primary).into(),
                color(&theme.selection).into(),
                cx,
            );
        });
        let form = form_colors(theme.dark);
        let query = self.search.read(cx).text().to_owned();
        let searching = !query.trim().is_empty();
        let space = self.space(cx);
        let profile = self.shell.read(cx).store.engine_profile(&space);
        let Some(roots) = self
            .shell
            .read(cx)
            .store
            .bookmarks
            .roots
            .get(&space)
            .cloned()
        else {
            return div()
                .size_full()
                .flex()
                .flex_col()
                .line_height(gpui::relative(1.2))
                .child(empty_state(
                    &theme,
                    "bookmark",
                    "Bookmarks are loading",
                    None,
                ))
                .into_any_element();
        };
        // The folder shown is the bar until one is picked, and again when it goes.
        let b = &self.shell.read(cx).store;
        if self.folder.as_ref().is_none_or(|f| {
            !b.bookmarks
                .nodes
                .get(f)
                .is_some_and(BookmarkNode::is_folder)
        }) {
            self.folder = Some(roots.bar.clone());
        }
        let expanded = self
            .expanded
            .get_or_insert_with(|| expanded_for(&b.bookmarks, &roots, self.folder.as_deref()))
            .clone();
        let ids = list_ids(&b.bookmarks, &roots, self.folder.as_deref(), &query);
        if self.shown != (self.folder.clone(), query.clone()) {
            self.shown = (self.folder.clone(), query.clone());
            self.selected.clear();
        }
        self.selected.retain(|s| ids.contains(s));
        let tree = folder_rows(&b.bookmarks, &roots, &expanded);
        let folder_title = self
            .folder
            .as_ref()
            .and_then(|f| match b.bookmarks.nodes.get(f) {
                Some(BookmarkNode::Folder { title, .. }) => Some(title.clone()),
                _ => None,
            })
            .unwrap_or_default();
        struct Row {
            id: String,
            folder: bool,
            title: String,
            detail: String,
            url: Option<String>,
            favicon: Option<String>,
        }
        let rows: Vec<Row> = ids
            .iter()
            .filter_map(|id| {
                let node = b.bookmarks.nodes.get(id)?;
                Some(match node {
                    BookmarkNode::Url {
                        title,
                        url,
                        favicon,
                        ..
                    } => Row {
                        id: id.clone(),
                        folder: false,
                        title: if title.is_empty() {
                            url.clone()
                        } else {
                            title.clone()
                        },
                        detail: if searching {
                            path_label(&b.bookmarks, id)
                        } else {
                            host_label(url)
                        },
                        url: Some(url.clone()),
                        favicon: favicon.clone(),
                    },
                    BookmarkNode::Folder {
                        title, children, ..
                    } => Row {
                        id: id.clone(),
                        folder: true,
                        title: title.clone(),
                        detail: if searching {
                            path_label(&b.bookmarks, id)
                        } else {
                            let n = children.len();
                            format!("{n} item{}", if n == 1 { "" } else { "s" })
                        },
                        url: None,
                        favicon: None,
                    },
                })
            })
            .collect();
        let folders: Rc<Vec<bool>> = Rc::new(rows.iter().map(|r| r.folder).collect());
        let ids = Rc::new(ids);

        // MARK: Header

        let actions: Vec<AnyElement> = if self.selected.is_empty() {
            vec![
                super::icon_button(
                    "bookmarks-organize",
                    "ellipsis.circle",
                    15.,
                    30.,
                    7.,
                    "Organize",
                    &theme,
                )
                .on_click(cx.listener(|this, _, _, cx| this.organize_menu(cx)))
                .into_any_element(),
            ]
        } else {
            vec![
                div()
                    .text_size(px(12.))
                    .text_color(color(&theme.text_secondary))
                    .child(SharedString::from(format!(
                        "{} selected",
                        self.selected.len()
                    )))
                    .into_any_element(),
                button("bookmarks-delete", "Delete", true, &theme)
                    .on_click(cx.listener(|this, _, _, cx| {
                        let picked = this.selected.clone();
                        this.remove(picked, cx);
                    }))
                    .into_any_element(),
            ]
        };
        let header = page_header(
            &theme,
            "Bookmarks",
            search_box(&theme, self.search.clone().into_any_element()),
            actions,
        );

        // MARK: The folder tree

        let tree_ids: Rc<Vec<String>> = Rc::new(tree.iter().map(|r| r.id.clone()).collect());
        let into = match &self.drop {
            Some(Drop::Into(id)) => Some(id.clone()),
            _ => None,
        };
        let tree_rows = tree.into_iter().map(|row| {
            let selected = !searching && self.folder.as_deref() == Some(row.id.as_str());
            let open = expanded.contains(&row.id);
            let (text, icon) = if selected {
                (
                    gpui::Rgba::from(gpui::white()),
                    gpui::Rgba::from(gpui::white()),
                )
            } else {
                (color(&theme.text_primary), color(&theme.icon))
            };
            let id = row.id.clone();
            div()
                .id(SharedString::from(format!("tree-{}", row.id)))
                .h(px(TREE_ROW))
                .flex()
                .items_center()
                .pl(px(4. + row.depth as f32 * 16.))
                .pr(px(8.))
                .rounded(px(6.))
                .when(selected, |d| d.bg(color(form.accent)))
                .when(!selected, |d| d.hover(|d| d.bg(color(form.selected))))
                .when(into.as_deref() == Some(row.id.as_str()), |d| {
                    d.bg(color(&format!("{}40", form.accent)))
                })
                .on_click(cx.listener({
                    let id = id.clone();
                    move |this, _, _, cx| this.open_folder_view(&id, cx)
                }))
                .child(
                    div()
                        .id(SharedString::from(format!("tree-chevron-{}", row.id)))
                        .w(px(16.))
                        .h_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(row.has_children, |d| {
                            d.child(
                                Icon::new(if open {
                                    "chevron.down"
                                } else {
                                    "chevron.right"
                                })
                                .size(9.)
                                .weight(600)
                                .color(if selected {
                                    color("#FFFFFFCC")
                                } else {
                                    color(&theme.text_secondary)
                                }),
                            )
                            .on_click(cx.listener({
                                let id = id.clone();
                                move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    if let Some(expanded) = &mut this.expanded
                                        && !expanded.remove(&id)
                                    {
                                        expanded.insert(id.clone());
                                    }
                                    cx.notify();
                                }
                            }))
                        }),
                )
                .child(
                    div()
                        .size(px(18.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(Icon::new("folder").size(13.).color(icon)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .ml(px(6.))
                        .truncate()
                        .text_size(px(13.))
                        .text_color(text)
                        .child(SharedString::from(row.title)),
                )
        });
        let tree_panel = div()
            .id("bookmarks-tree")
            .w(px(TREE_WIDTH))
            .flex_none()
            .h_full()
            .overflow_y_scroll()
            .track_scroll(&self.tree_scroll)
            .py(px(TREE_PAD))
            .on_drag_move::<BookmarkDrag>(cx.listener({
                let tree_ids = tree_ids.clone();
                move |this, event: &DragMoveEvent<BookmarkDrag>, _, cx| {
                    this.drag_over_tree(event, &tree_ids, cx)
                }
            }))
            .children(tree_rows);

        // MARK: The rows

        let list_title = if searching {
            format!("Results for \u{201c}{}\u{201d}", query.trim())
        } else {
            folder_title
        };
        let shown_folder = self.folder.clone().filter(|_| !searching);
        let mut group = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .rounded(px(12.))
            .bg(color(form.group))
            .border(px(1.))
            .border_color(color(form.group_border))
            .overflow_hidden()
            .child(
                div()
                    .h(px(40.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .px(px(14.))
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(13.))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .text_color(color(&theme.text_primary))
                            .child(SharedString::from(list_title)),
                    )
                    .when_some(shown_folder, |d, folder| {
                        d.child(
                            button("bookmarks-open-all", "Open All", false, &theme)
                                .when(ids.is_empty(), |b| b.opacity(0.45))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.open_all(&folder, FolderMode::Tabs, cx)
                                })),
                        )
                    }),
            )
            .child(div().h(px(1.)).flex_none().bg(color(form.separator)));
        if rows.is_empty() {
            group = group.child(empty_state_sized(
                &theme,
                if searching {
                    "magnifyingglass"
                } else {
                    "bookmark"
                },
                26.,
                36.,
                if searching {
                    "No search results found"
                } else {
                    "This folder is empty"
                },
                None,
            ));
        } else {
            let items: Vec<ListItem> = std::iter::once(ListItem::new("top", LIST_PAD))
                .chain(rows.iter().map(|r| ListItem::new(r.id.clone(), ROW)))
                .chain([ListItem::new("bottom", LIST_PAD)])
                .collect();
            let indicator = match &self.drop {
                Some(Drop::At { index, .. }) => Some(*index),
                _ => None,
            };
            let ctx = Rc::new(RowContext {
                this: cx.entity(),
                shell: self.shell.clone(),
                window_id: self.window_id.clone(),
                profile,
                theme: theme.clone(),
                selected: self.selected.clone(),
                into: into.clone(),
                indicator,
                count: rows.len(),
                searching,
                ids: ids.clone(),
                slide: self
                    .slide
                    .as_ref()
                    .and_then(|(id, _, dy)| dy.map(|dy| (id.clone(), dy))),
            });
            let rows = Rc::new(rows);
            let list = virtual_list("bookmarks-list", &items, &self.scroll, {
                let rows = rows.clone();
                move |range, _, cx| {
                    range
                        .map(
                            |i| match i.checked_sub(1).and_then(|i| rows.get(i).map(|r| (i, r))) {
                                Some((index, r)) => bookmark_row(
                                    &ctx,
                                    index,
                                    &r.id,
                                    r.folder,
                                    &r.title,
                                    &r.detail,
                                    r.url.as_deref(),
                                    r.favicon.as_deref(),
                                    cx,
                                ),
                                None => div().into_any_element(),
                            },
                        )
                        .collect()
                }
            });
            group = group.child(
                div()
                    .id("bookmarks-rows")
                    .flex_1()
                    .min_h_0()
                    .px(px(LIST_PAD))
                    .track_focus(&self.focus)
                    .on_key_down(cx.listener({
                        let ids = ids.clone();
                        move |this, event: &KeyDownEvent, _, cx| this.key_down(event, &ids, cx)
                    }))
                    .on_drag_move::<BookmarkDrag>(cx.listener({
                        let (ids, folders) = (ids.clone(), folders.clone());
                        move |this, event: &DragMoveEvent<BookmarkDrag>, _, cx| {
                            this.drag_over_list(event, &ids, &folders, cx)
                        }
                    }))
                    .child(list),
            );
        }

        let body = div()
            .id("bookmarks-body")
            .flex_1()
            .min_h_0()
            .flex()
            .px(px(16.))
            .pb(px(16.))
            .gap(px(16.))
            .on_drop::<BookmarkDrag>(cx.listener({
                let ids = ids.clone();
                move |this, drag: &BookmarkDrag, _, cx| this.dropped(drag, &ids, cx)
            }))
            .child(tree_panel)
            .child(group);

        div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .line_height(gpui::relative(1.2))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.slide = None;
                    this.set_drop(None, cx)
                }),
            )
            .capture_any_mouse_up(cx.listener(|this, _, _, cx| {
                if this.slide.take().is_some_and(|(_, _, dy)| dy.is_some()) {
                    cx.notify();
                }
            }))
            .on_drag_move::<BookmarkDrag>(cx.listener(
                |this, event: &DragMoveEvent<BookmarkDrag>, _, cx| {
                    if let Some((_, from, dy)) = this.slide.as_mut() {
                        *dy = Some(f32::from(event.event.position.y - *from));
                        cx.notify();
                    }
                },
            ))
            .child(header)
            .child(body)
            .when_some(self.undo.clone(), |d, (_, count, _)| {
                d.child(undo_toast(&theme, count, cx))
            })
            .into_any_element()
    }
}

/// What every row draws with and acts on.
struct RowContext {
    this: Entity<BookmarksPage>,
    shell: Entity<Shell>,
    window_id: String,
    profile: String,
    theme: Rc<Theme>,
    selected: Vec<String>,
    into: Option<String>,
    indicator: Option<usize>,
    count: usize,
    searching: bool,
    ids: Rc<Vec<String>>,
    /// The row being dragged, and how far it has slid.
    slide: Option<(String, f32)>,
}

#[allow(clippy::too_many_arguments)]
fn bookmark_row(
    ctx: &Rc<RowContext>,
    index: usize,
    id: &str,
    folder: bool,
    title: &str,
    detail: &str,
    url: Option<&str>,
    favicon: Option<&str>,
    cx: &mut App,
) -> AnyElement {
    let theme = &ctx.theme;
    let form = form_colors(theme.dark);
    let selected = ctx.selected.iter().any(|s| s == id);
    let highlighted = ctx.into.as_deref() == Some(id);
    let icon = if folder {
        Icon::new("folder")
            .size(14.)
            .color(color(&theme.icon))
            .into_any_element()
    } else {
        let url = url.unwrap_or_default();
        match ctx.shell.update(cx, |shell, _| {
            shell.engine.favicon(&ctx.profile, url, favicon)
        }) {
            Some(image) => img(image).size(px(16.)).rounded(px(3.)).into_any_element(),
            None => crate::pages::favicon_fallback(url, theme),
        }
    };
    let bg = if selected {
        Some(color(&format!(
            "{}{}",
            form.accent,
            if theme.dark { "59" } else { "33" }
        )))
    } else if highlighted {
        Some(color(&format!("{}40", form.accent)))
    } else {
        None
    };
    let group: SharedString = "bookmark-row".into();
    let id_owned = id.to_owned();
    let url_owned = url.map(str::to_owned);
    let drag = BookmarkDrag {
        ids: dragged(&ctx.ids, &ctx.selected, id),
    };
    let menu = {
        let (ctx, id) = (ctx.clone(), id_owned.clone());
        move |cx: &mut App| {
            let ids = ctx.ids.clone();
            let searching = ctx.searching;
            ctx.this
                .update(cx, |page, cx| page.row_menu(&id, &ids, searching, cx));
        }
    };
    let row = div()
        .id(SharedString::from(format!("bookmark-{id}")))
        .group(group.clone())
        .relative()
        .h(px(ROW))
        .flex()
        .items_center()
        .px(px(10.))
        .gap(px(10.))
        .rounded(px(7.))
        .when_some(bg, |d, bg| d.bg(bg))
        .when(bg.is_none(), |d| d.hover(|d| d.bg(color(&theme.row_hover))))
        .on_click({
            let (ctx, id, url) = (ctx.clone(), id_owned.clone(), url_owned.clone());
            move |event, window, cx| {
                let this = ctx.this.clone();
                window.focus(&this.read(cx).focus.clone(), cx);
                let m = event.modifiers();
                if event.click_count() >= 2 {
                    match &url {
                        Some(url) => {
                            open_from_page(&ctx.shell, &ctx.window_id, url, OpenMode::Current, cx)
                        }
                        None => this.update(cx, |page, cx| page.open_folder_view(&id, cx)),
                    }
                    return;
                }
                let ids = ctx.ids.clone();
                this.update(cx, |page, cx| {
                    select(
                        &ids,
                        &mut page.selected,
                        &mut page.anchor,
                        &id,
                        m.platform,
                        m.shift,
                    );
                    cx.notify();
                });
            }
        })
        .on_mouse_up(MouseButton::Middle, {
            let (ctx, url) = (ctx.clone(), url_owned.clone());
            move |_, _, cx| {
                if let Some(url) = &url {
                    open_from_page(
                        &ctx.shell,
                        &ctx.window_id,
                        url,
                        open_mode_for(false, false, false, true),
                        cx,
                    );
                }
            }
        })
        .on_mouse_down(MouseButton::Right, {
            let menu = menu.clone();
            move |_, _, cx| {
                cx.stop_propagation();
                menu(cx);
            }
        })
        .on_mouse_down(MouseButton::Left, {
            let (this, id) = (ctx.this.clone(), id_owned.clone());
            move |event, _, cx| {
                this.update(cx, |page, _| {
                    page.slide = Some((id.clone(), event.position.y, None))
                });
            }
        })
        .on_drag(drag, |_, _, _, cx| cx.new(|_| NoGhost))
        .child(
            div()
                .flex_none()
                .size(px(16.))
                .flex()
                .items_center()
                .justify_center()
                .child(icon),
        )
        .child(
            div()
                .min_w_0()
                .flex_shrink_1()
                .truncate()
                .text_size(px(13.))
                .text_color(color(&theme.text_primary))
                .child(SharedString::from(title.to_owned())),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(12.))
                .text_color(color(&theme.text_tertiary))
                .child(SharedString::from(detail.to_owned())),
        )
        .child(
            super::icon_button(
                SharedString::from(format!("bookmark-more-{id}")),
                "ellipsis",
                13.,
                24.,
                6.,
                "More actions",
                theme,
            )
            .invisible()
            .group_hover(group, |s| s.visible())
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                menu(cx);
            }),
        )
        .when(ctx.indicator == Some(index), |d| {
            d.child(drop_line(form.accent, true))
        })
        .when(
            ctx.indicator == Some(ctx.count) && index + 1 == ctx.count,
            |d| d.child(drop_line(form.accent, false)),
        );
    // Dragged, the row slides with the pointer over the others, a little see-through.
    match ctx.slide.as_ref().filter(|(s, _)| s == id) {
        Some((_, dy)) => {
            let row = if bg.is_none() {
                row.bg(color(&theme.row_hover))
            } else {
                row
            };
            let lifted = div()
                .relative()
                .top(px(*dy))
                .rounded(px(7.))
                .line_height(gpui::relative(1.2))
                .bg(color(&theme.card))
                .opacity(0.85)
                .child(row);
            div()
                .h(px(ROW))
                .child(bay_widgets::lifted(lifted))
                .into_any_element()
        }
        None => row.into_any_element(),
    }
}

fn drop_line(accent: &str, top: bool) -> impl IntoElement {
    div()
        .absolute()
        .left(px(8.))
        .right(px(8.))
        .h(px(2.))
        .rounded(px(1.))
        .bg(color(accent))
        .when(top, |d| d.top(px(-1.)))
        .when(!top, |d| d.bottom(px(-1.)))
}

/// "N items deleted" with Undo, for a while (UndoToast).
fn undo_toast(theme: &Theme, count: usize, cx: &mut Context<BookmarksPage>) -> impl IntoElement {
    div()
        .absolute()
        .left_0()
        .right_0()
        .bottom(px(24.))
        .flex()
        .justify_center()
        .child(
            div()
                .h(px(38.))
                .pl(px(16.))
                .pr(px(8.))
                .flex()
                .items_center()
                .gap(px(14.))
                .rounded(px(10.))
                .bg(color(if theme.dark { "#3A3A3C" } else { "#2C2C2E" }))
                .shadow_lg()
                .child(div().text_size(px(13.)).text_color(gpui::white()).child(
                    SharedString::from(format!(
                        "{count} item{} deleted",
                        if count == 1 { "" } else { "s" }
                    )),
                ))
                .child(
                    div()
                        .id("bookmarks-undo")
                        .h(px(26.))
                        .px(px(10.))
                        .flex()
                        .items_center()
                        .rounded(px(6.))
                        .text_size(px(13.))
                        .font_weight(gpui::FontWeight::SEMIBOLD)
                        .text_color(color("#64A8FF"))
                        .on_click(cx.listener(|this, _, _, cx| this.undo_remove(cx)))
                        .child("Undo"),
                ),
        )
}
