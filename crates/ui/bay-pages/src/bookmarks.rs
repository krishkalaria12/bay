//! bay://bookmarks: the folder tree beside the open folder's rows, or every match for a search. Rows are picked as in the
//! system's file manager, dragged to reorder or into folders, opened, and removed with Undo.

use std::collections::HashSet;
use std::rc::Rc;

use bay_host::{HostExt, Toast};
use bay_parts::page::{Host, open_from_page, page_favicon, page_theme};
use bay_runtime::bookmarks_page::{
    BookmarksPageCache, Drop, DropOver, FolderRow, apply_drop, bookmark_space_id, drop_for,
    expanded_for, folder_rows, path_label, select,
};
use bay_runtime::history_page::site_beside;
use bay_runtime::open::{
    FOLDER_CONFIRM_OVER, FolderMode, OpenMode, folder_urls, open_folder, open_mode_for,
};
use bay_runtime::prompts::dialog::ConfirmOptions;
use bay_state::store::{BookmarkNode, Roots};
use bay_theme::design::{Ground, Roles, TextRole, corner, space};
use bay_widgets::list_keys::{Ask, ListKeys};
use bay_widgets::text_input::{TextChanged, TextInput};
use bay_widgets::ui::{
    Button, ButtonKind, ButtonSize, Field, IconButton, IconButtonSize, ListRow, Notice, Select,
    by_width, column, column_margin, ink, page_header, picked_count, style_field, text, well,
};
use bay_widgets::{Icon, ListLayout, MenuItem, virtual_list_shared};
use gpui::{
    AnyElement, App, AppContext, Context, DragMoveEvent, Entity, InteractiveElement, IntoElement,
    KeyDownEvent, MouseButton, ParentElement, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px,
};

use super::folder_tree::{FolderState, FolderTree};

const ROW: f32 = ListRow::HEIGHT;
const TREE_ROW: f32 = ListRow::HEIGHT;
const TREE_WIDTH: f32 = 200.;
/// The narrowest page with room for the tree beside the list.
const WITH_TREE: f32 = 600.;
const LIST_PAD: f32 = space::TIGHT;
/// The room for a word where there are no rows.
const NOTHING: f32 = 176.;

/// The rows a drag holds.
#[derive(Clone)]
pub struct BookmarkDrag {
    ids: Rc<Vec<String>>,
}

/// What a drag shows under the pointer: nothing, the row itself slides.
struct NoGhost;

impl Render for NoGhost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

struct SelectionCache {
    list_gen: u64,
    selected_rev: u64,
    selected_set: Rc<HashSet<String>>,
    drag_selected: Rc<Vec<String>>,
}

pub struct BookmarksPage {
    host: Host,
    window_id: String,
    search: Entity<TextInput>,
    /// The folder shown; the bar until one is picked.
    folder: Option<String>,
    roots: Option<Roots>,
    expanded: Option<HashSet<String>>,
    expanded_rev: u64,
    selected: Vec<String>,
    selected_rev: u64,
    anchor: Option<String>,
    /// What the last list showed, to drop picks when it changes.
    shown: (Option<String>, String),
    cache: BookmarksPageCache,
    list_layout: Option<(usize, Rc<ListLayout>)>,
    selection_cache: Option<SelectionCache>,
    drop: Option<Drop>,
    keys: ListKeys,
    scroll: ScrollHandle,
    tree_scroll: ScrollHandle,
    /// The row pressed, where, and once it's dragged how far it has slid.
    slide: Option<(String, gpui::Pixels, Option<f32>)>,
}

impl BookmarksPage {
    pub fn new(host: Host, window_id: &str, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| TextInput::new("Search bookmarks", cx));
        cx.subscribe_in(&search, window, |_, _, _: &TextChanged, _, cx| cx.notify())
            .detach();
        host.observe(cx).detach();
        Self {
            host,
            window_id: window_id.to_owned(),
            search,
            folder: None,
            roots: None,
            expanded: None,
            expanded_rev: 0,
            selected: Vec::new(),
            selected_rev: 0,
            anchor: None,
            shown: (None, String::new()),
            cache: BookmarksPageCache::default(),
            list_layout: None,
            selection_cache: None,
            drop: None,
            keys: ListKeys::new(cx),
            scroll: ScrollHandle::new(),
            tree_scroll: ScrollHandle::new(),
            slide: None,
        }
    }

    fn clear_selection(&mut self) {
        if !self.selected.is_empty() {
            self.selected.clear();
            self.selected_rev = self.selected_rev.wrapping_add(1);
        }
    }

    fn select_row(&mut self, ids: &[String], id: &str, command: bool, shift: bool) {
        select(
            ids,
            &mut self.selected,
            &mut self.anchor,
            id,
            command,
            shift,
        );
        self.selected_rev = self.selected_rev.wrapping_add(1);
    }

    fn select_all(&mut self, ids: &[String]) {
        self.selected.clear();
        self.selected.extend(ids.iter().cloned());
        self.selected_rev = self.selected_rev.wrapping_add(1);
    }

    fn prune_selection(&mut self, ids: &[String]) {
        if self.selected.is_empty() {
            return;
        }
        let before = self.selected.len();
        if self.selected.len() > 8 {
            let present: HashSet<&str> = ids.iter().map(String::as_str).collect();
            self.selected.retain(|s| present.contains(s.as_str()));
        } else {
            self.selected.retain(|s| ids.iter().any(|id| id == s));
        }
        if self.selected.len() != before {
            self.selected_rev = self.selected_rev.wrapping_add(1);
        }
    }

    fn cached_selection(
        &mut self,
        ids: &Rc<Vec<String>>,
        list_gen: u64,
    ) -> (Rc<HashSet<String>>, Rc<Vec<String>>) {
        if let Some(cached) = &self.selection_cache
            && cached.list_gen == list_gen
            && cached.selected_rev == self.selected_rev
        {
            return (cached.selected_set.clone(), cached.drag_selected.clone());
        }
        let (selected_set, drag_selected) = if self.selected.is_empty() {
            (Rc::new(HashSet::new()), Rc::new(Vec::new()))
        } else {
            let set: HashSet<String> = self.selected.iter().cloned().collect();
            let drag = if set.len() == 1 {
                Rc::new(vec![self.selected[0].clone()])
            } else if set.len() == ids.len() && ids.iter().all(|id| set.contains(id.as_str())) {
                ids.clone()
            } else {
                Rc::new(
                    ids.iter()
                        .filter(|id| set.contains(id.as_str()))
                        .cloned()
                        .collect(),
                )
            };
            (Rc::new(set), drag)
        };
        self.selection_cache = Some(SelectionCache {
            list_gen,
            selected_rev: self.selected_rev,
            selected_set: selected_set.clone(),
            drag_selected: drag_selected.clone(),
        });
        (selected_set, drag_selected)
    }

    fn cached_layout(&mut self, count: usize) -> Rc<ListLayout> {
        if let Some((cached_count, layout)) = &self.list_layout
            && *cached_count == count
        {
            return layout.clone();
        }
        let layout = Rc::new(ListLayout::from_heights(
            std::iter::once(LIST_PAD)
                .chain(std::iter::repeat_n(ROW, count))
                .chain(std::iter::once(LIST_PAD)),
        ));
        self.list_layout = Some((count, layout.clone()));
        layout
    }

    fn space(&self, cx: &App) -> String {
        bookmark_space_id(self.host.store(cx), &self.window_id)
    }

    fn open_folder_view(&mut self, id: &str, cx: &mut Context<Self>) {
        self.search.update(cx, |field, cx| field.set_text("", cx));
        self.folder = Some(id.to_owned());
        let b = self.host.store(cx);
        if let Some(expanded) = &mut self.expanded {
            let before = expanded.len();
            expanded.extend(
                b.bookmarks
                    .ancestors(id)
                    .into_iter()
                    .map(|a| a.id().to_owned()),
            );
            if expanded.len() != before {
                self.expanded_rev = self.expanded_rev.wrapping_add(1);
            }
        }
        cx.notify();
    }

    fn remove(&mut self, ids: Vec<String>, cx: &mut Context<Self>) {
        if ids.is_empty() {
            return;
        }
        self.clear_selection();
        let space = self.space(cx);
        let mut undo = None;
        self.host
            .edit(cx, |b| undo = b.remove_bookmarks_with_undo(&space, &ids));
        let Some(undo_id) = undo else {
            return;
        };
        let count = self
            .host
            .store(cx)
            .bookmark_undo
            .iter()
            .find(|u| u.id == undo_id)
            .map_or(0, |u| u.removed.places.len());
        let title = if count == 1 {
            "Deleted 1 bookmark".to_owned()
        } else {
            format!("Deleted {count} bookmarks")
        };
        let undo = self.host.clone();
        let toast = Toast::new("trash", title).action("Undo", move |cx| {
            undo.edit(cx, |b| b.restore_removed_bookmarks(&undo_id));
        });
        self.host.toast(cx, &self.window_id, toast);
        cx.notify();
    }

    /// Open All, asking first for a big folder.
    fn open_all(&mut self, folder: &str, mode: FolderMode, cx: &mut Context<Self>) {
        let count = folder_urls(self.host.store(cx), folder).len();
        let (folder, w) = (folder.to_owned(), self.window_id.clone());
        let options = ConfirmOptions::new(
            &format!("Open {count} tabs?"),
            "This folder has a lot of bookmarks.",
            "Open All",
        )
        .within(&w);
        let open = move |b: &mut bay_state::Browser| open_folder(b, &folder, Some(&w), mode);
        if count > FOLDER_CONFIRM_OVER {
            let weak = self.host.weak();
            self.host.when_confirmed(
                options,
                cx,
                Box::new(move |cx| {
                    if let Some(host) = weak() {
                        host.edit(cx, open);
                    }
                }),
            );
        } else {
            self.host.edit(cx, open);
        }
    }

    /// Opens the bookmark sheet: on a bookmark or folder, or to add one into the folder shown.
    fn edit(&mut self, id: Option<&str>, folder: bool, cx: &mut Context<Self>) {
        let space = self.space(cx);
        let parent = self.folder.clone();
        let w = self.window_id.clone();
        if let Some(request) = bay_runtime::bookmark_dialog::edit_bookmark(
            self.host.store(cx),
            id,
            Some(&w),
            Some(&space),
            parent.as_deref(),
            folder,
        ) {
            self.host.show_bookmark_dialog(request, cx);
        }
    }

    /// The … in the header.
    fn organize_menu(&mut self, cx: &mut Context<Self>) {
        let items = [
            MenuItem::action("bookmark", "Add New Bookmark…"),
            MenuItem::action("folder", "Add New Folder…"),
            MenuItem::separator(),
            MenuItem::action("import", "Import Bookmarks…"),
        ];
        let Some(origin) = self.host.menu_parent(&self.window_id, cx) else {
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
                    Some("import") => this.host.import(None, cx),
                    _ => {}
                }
            });
        });
    }

    /// A row's menu.
    fn row_menu(&mut self, id: &str, ids: &[String], searching: bool, cx: &mut Context<Self>) {
        if !self.selected.iter().any(|s| s == id) {
            self.select_row(ids, id, false, false);
            cx.notify();
        }
        let Some(node) = self.host.store(cx).bookmarks.nodes.get(id).cloned() else {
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
                let count = folder_urls(self.host.store(cx), id).len();
                vec![
                    MenuItem::action("openAll", format!("Open All ({count})")),
                    MenuItem::action("openAllWindow", "Open All in New Window"),
                    MenuItem::action("spaceCopy", "Copy to New Space…").enabled(
                        self.host
                            .store(cx)
                            .windows
                            .get(&self.window_id)
                            .is_some_and(|w| !w.incognito && !w.is_small()),
                    ),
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
        let Some(origin) = self.host.menu_parent(&self.window_id, cx) else {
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
                let Some(node) = this.host.store(cx).bookmarks.nodes.get(id).cloned() else {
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
                    Some("spaceCopy") => {
                        this.host
                            .copy_folder_to_space(&this.window_id, &space, id, cx);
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
                    open_from_page(&this.host, &this.window_id, &url, mode, cx);
                }
            });
        });
    }

    fn open(&mut self, id: &str, mode: OpenMode, cx: &mut Context<Self>) {
        match self.host.store(cx).bookmarks.nodes.get(id) {
            Some(BookmarkNode::Url { url, .. }) => {
                let url = url.clone();
                open_from_page(&self.host, &self.window_id, &url, mode, cx);
            }
            Some(BookmarkNode::Folder { .. }) => self.open_folder_view(id, cx),
            None => {}
        }
    }

    fn key(
        &mut self,
        event: &KeyDownEvent,
        ids: &[String],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // The first arrow into a list picks where the keyboard already is.
        let fresh = self.selected.is_empty();
        let before = self.keys.at(ids);
        let Some(ask) = self.keys.key(event, ids, window, cx) else {
            return;
        };
        cx.stop_propagation();
        cx.notify();
        if let (Ask::Moved { extend: false }, true, Some(at)) = (ask, fresh, before) {
            self.keys.put(&ids[at], ids);
        }
        let Some(id) = self.keys.at(ids).and_then(|at| ids.get(at)).cloned() else {
            return;
        };
        match ask {
            Ask::Moved { extend } => {
                self.select_row(ids, &id, false, extend);
            }
            Ask::Pick => self.select_row(ids, &id, true, false),
            Ask::Open(m) => {
                let mode = if m.modified() {
                    open_mode_for(m.secondary(cx), m.shift, m.alt, false)
                } else {
                    OpenMode::Current
                };
                self.open(&id, mode, cx);
            }
            Ask::All => self.select_all(ids),
            Ask::Remove => {
                let picked = self.selected.clone();
                self.remove(picked, cx);
            }
        }
    }

    /// The folders as a menu, in a pane with no room for the tree.
    fn folder_menu(&mut self, cx: &mut Context<Self>) {
        let space = self.space(cx);
        let b = self.host.store(cx);
        let Some(roots) = b.bookmarks.roots.get(&space) else {
            return;
        };
        let every = b
            .bookmarks
            .nodes
            .values()
            .filter(|node| node.is_folder())
            .map(|node| node.id().to_owned())
            .collect();
        let items = folder_rows(&b.bookmarks, roots, &every)
            .into_iter()
            .map(|row| {
                let shown = self.folder.as_deref() == Some(row.id.as_str());
                let title = format!("{}{}", "    ".repeat(row.depth), row.title);
                MenuItem::action(row.id, title).checked(shown)
            })
            .collect();
        let this = cx.weak_entity();
        bay_parts::page::window_menu(
            &self.host,
            &self.window_id,
            items,
            cx,
            move |_, _, choice, cx| {
                if let Some(id) = choice {
                    let _ = this.update(cx, |this, cx| this.open_folder_view(id, cx));
                }
            },
        );
    }

    fn toggle_folder(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(expanded) = &mut self.expanded {
            if !expanded.remove(id) {
                expanded.insert(id.to_owned());
            }
            self.expanded_rev = self.expanded_rev.wrapping_add(1);
        }
        cx.notify();
    }

    /// Where a drag over the rows lands, from the pointer's place in the list.
    fn drag_over_list(
        &mut self,
        event: &DragMoveEvent<BookmarkDrag>,
        ids: &[String],
        cx: &mut Context<Self>,
    ) {
        let pos = event.event.position;
        // The page under a short list is its end too.
        let across = event.bounds.left() <= pos.x && pos.x < event.bounds.right();
        let over = across && pos.y >= event.bounds.top();
        let next = if over {
            let y = f32::from(pos.y.min(event.bounds.bottom()) - event.bounds.top())
                - f32::from(self.scroll.offset().y)
                - LIST_PAD;
            let at = (y / ROW).floor().max(0.) as usize;
            let searching = !self.search.read(cx).text().trim().is_empty();
            let moving = event.drag(cx).ids.clone();
            let target = match ids.get(at) {
                Some(id) => {
                    let folder = self
                        .host
                        .store(cx)
                        .bookmarks
                        .nodes
                        .get(id)
                        .is_some_and(BookmarkNode::is_folder);
                    DropOver::Row {
                        id: id.clone(),
                        index: at,
                        folder,
                        fraction: (y - at as f32 * ROW) / ROW,
                    }
                }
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
            drop_for(&target, &moving, self.folder.as_deref(), searching)
        } else {
            None
        };
        if over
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
            - LIST_PAD;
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
            self.host.edit(cx, |b| apply_drop(b, &drop, &moving, &ids));
        }
        cx.notify();
    }
}

/// One row's part of the store.
struct Shown {
    id: String,
    folder: bool,
    title: String,
    detail: String,
    url: String,
    favicon: Option<String>,
}

fn shown(b: &bay_state::Browser, id: &str, searching: bool) -> Option<Shown> {
    let place = |detail: String| {
        if searching {
            path_label(&b.bookmarks, id)
        } else {
            detail
        }
    };
    Some(match b.bookmarks.nodes.get(id)? {
        BookmarkNode::Url {
            title,
            url,
            favicon,
            ..
        } => {
            let title = if title.is_empty() { url } else { title };
            Shown {
                id: id.to_owned(),
                folder: false,
                title: title.clone(),
                detail: place(site_beside(title, url).unwrap_or_default()),
                url: url.clone(),
                favicon: favicon.clone(),
            }
        }
        BookmarkNode::Folder {
            title, children, ..
        } => Shown {
            id: id.to_owned(),
            folder: true,
            title: title.clone(),
            detail: place(match children.len() {
                1 => "1 item".to_owned(),
                n => format!("{n} items"),
            }),
            url: String::new(),
            favicon: None,
        },
    })
}

impl Render for BookmarksPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = page_theme(self.host.store(cx), &self.window_id, window);
        let r = theme.roles(Ground::Page);
        style_field(&self.search, &r, cx);
        let query = self.search.read(cx).text().to_owned();
        let searching = !query.trim().is_empty();
        let space = self.space(cx);
        let profile = self.host.store(cx).engine_profile(&space);
        let Some(roots) = self.host.store(cx).bookmarks.roots.get(&space).cloned() else {
            return Notice::loading("Loading bookmarks", &r).into_any_element();
        };
        if self.roots.as_ref() != Some(&roots) {
            self.roots = Some(roots.clone());
            self.folder = None;
            self.expanded = None;
            self.expanded_rev = self.expanded_rev.wrapping_add(1);
            self.clear_selection();
            self.anchor = None;
            self.drop = None;
            self.slide = None;
            self.scroll.scroll_to_item(0);
            self.tree_scroll.scroll_to_item(0);
        }
        // The folder shown is the bar until one is picked, and again when it goes.
        let (ids, list_changed, list_gen, tree, tree_ids, folder_title) = {
            let b = self.host.store(cx);
            if self.folder.as_ref().is_none_or(|f| {
                !b.bookmarks
                    .nodes
                    .get(f)
                    .is_some_and(BookmarkNode::is_folder)
            }) {
                self.folder = Some(roots.bar.clone());
            }
            if self.expanded.is_none() {
                self.expanded = Some(expanded_for(&b.bookmarks, &roots, self.folder.as_deref()));
                self.expanded_rev = self.expanded_rev.wrapping_add(1);
            }
            let (ids, list_changed) =
                self.cache
                    .list_ids(&b.bookmarks, &roots, self.folder.as_deref(), &query);
            let list_gen = self.cache.list_gen();
            let expanded = self.expanded.as_ref().expect("initialized above");
            let (tree, tree_ids, _) =
                self.cache
                    .folder_rows(&b.bookmarks, &roots, expanded, self.expanded_rev);
            let folder_title = self
                .folder
                .as_ref()
                .and_then(|f| match b.bookmarks.nodes.get(f) {
                    Some(BookmarkNode::Folder { title, .. }) => Some(title.clone()),
                    _ => None,
                })
                .unwrap_or_default();
            (ids, list_changed, list_gen, tree, tree_ids, folder_title)
        };
        if self.shown.0 != self.folder || self.shown.1 != query {
            self.shown.0.clone_from(&self.folder);
            self.shown.1.clone_from(&query);
            self.clear_selection();
        } else if list_changed {
            self.prune_selection(&ids);
        }
        let (selected_set, drag_selected) = self.cached_selection(&ids, list_gen);

        let actions: Vec<AnyElement> = if self.selected.is_empty() {
            vec![
                IconButton::new("bookmarks-organize", "ellipsis", "More Actions", &r)
                    .on_click(cx.listener(|this, _, _, cx| this.organize_menu(cx)))
                    .into_any_element(),
            ]
        } else {
            vec![
                picked_count(&r, self.selected.len()).into_any_element(),
                Button::new("bookmarks-delete", "Delete", &r)
                    .kind(ButtonKind::Destructive)
                    .on_click(cx.listener(|this, _, _, cx| {
                        let picked = this.selected.clone();
                        this.remove(picked, cx);
                    }))
                    .into_any_element(),
            ]
        };
        let search = Field::search(&self.search, &r).into_any_element();

        let into = match &self.drop {
            Some(Drop::Into(id)) => Some(id.clone()),
            _ => None,
        };
        let tree_panel = self.tree(&r, &tree, &tree_ids, into.as_deref(), searching, cx);

        let open_all = self.folder.clone().filter(|_| !searching).map(|folder| {
            Button::new("bookmarks-open-all", "Open All", &r)
                .size(ButtonSize::Small)
                .disabled(ids.is_empty())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.open_all(&folder, FolderMode::Tabs, cx);
                }))
        });
        let title = if searching {
            format!("Results for “{}”", query.trim())
        } else {
            folder_title.clone()
        };
        let title = text(TextRole::Section, r.text, title).truncate();
        // In a narrow pane the title is where the folder is picked.
        let folder_picker = (!searching).then(|| {
            Select::new("bookmarks-folder", "Folder", folder_title, &r)
                .size(ButtonSize::Small)
                .on_click(cx.listener(|this, _, _, cx| this.folder_menu(cx)))
        });
        let content_height = match ids.len() {
            0 => NOTHING,
            n => n as f32 * ROW + 2. * LIST_PAD,
        };
        let content = if ids.is_empty() {
            if searching {
                Notice::no_matches(&r)
            } else {
                Notice::empty("bookmark", "This folder is empty", &r)
            }
            .into_any_element()
        } else {
            self.list(
                &ids,
                selected_set,
                drag_selected,
                r,
                profile,
                into,
                searching,
                window,
                cx,
            )
        };

        let dropped = cx.listener({
            let ids = ids.clone();
            move |this, drag: &BookmarkDrag, _, cx| this.dropped(drag, &ids, cx)
        });
        div()
            .size_full()
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.slide = None;
                    this.set_drop(None, cx);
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
            .child(by_width(move |width, _, _| {
                let with_tree = width >= WITH_TREE;
                let title = match folder_picker.filter(|_| !with_tree) {
                    Some(picker) => picker.into_any_element(),
                    None => title.into_any_element(),
                };
                let heading = div()
                    .flex_none()
                    .p(px(space::SMALL))
                    .pl(px(space::ROW))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(space::SMALL))
                    .min_h(px(ButtonSize::Small.height() + 2. * space::SMALL))
                    .child(div().min_w_0().child(title))
                    .children(open_all);
                let list = well(&r)
                    .rounded(px(corner::CARD))
                    .flex_1()
                    .min_w_0()
                    .self_start()
                    .max_h_full()
                    .overflow_hidden()
                    .child(heading)
                    .child(div().flex_none().h(px(1.)).bg(ink(r.separator)))
                    .child(div().h(px(content_height)).min_h_0().child(content));
                let body = div()
                    .id("bookmarks-body")
                    .size_full()
                    .flex()
                    .pb(px(space::PAGE))
                    .gap(px(space::BLOCK))
                    .on_drop::<BookmarkDrag>(dropped)
                    .when(with_tree, |d| d.child(tree_panel))
                    .child(list);
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .child(page_header(
                        &r,
                        width,
                        column_margin(width),
                        "Bookmarks",
                        Some(search),
                        actions,
                    ))
                    .child(div().flex_1().min_h_0().child(column(body)))
                    .into_any_element()
            }))
            .into_any_element()
    }
}

impl BookmarksPage {
    fn tree(
        &self,
        roles: &Roles,
        rows: &Rc<Vec<FolderRow>>,
        tree_ids: &Rc<Vec<String>>,
        into: Option<&str>,
        searching: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ids = tree_ids.clone();
        let (choose, toggle) = (cx.entity(), cx.entity());
        let drag = cx.listener(move |this, event: &DragMoveEvent<BookmarkDrag>, _, cx| {
            this.drag_over_tree(event, &ids, cx);
        });
        let expanded = self.expanded.as_ref();
        FolderTree::new(
            "bookmarks-tree",
            roles,
            (**rows).clone(),
            |id| FolderState {
                chosen: !searching && self.folder.as_deref() == Some(id),
                open: expanded.is_some_and(|set| set.contains(id)),
                aimed: into == Some(id),
            },
            &self.tree_scroll,
            move |id, cx| choose.update(cx, |this, cx| this.open_folder_view(id, cx)),
            move |id, cx| toggle.update(cx, |this, cx| this.toggle_folder(id, cx)),
        )
        .dress(|d| {
            d.w(px(TREE_WIDTH))
                .flex_none()
                .h_full()
                .py(px(LIST_PAD))
                .on_drag_move::<BookmarkDrag>(drag)
        })
        .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn list(
        &mut self,
        ids: &Rc<Vec<String>>,
        selected: Rc<HashSet<String>>,
        drag_selected: Rc<Vec<String>>,
        roles: Roles,
        profile: String,
        into: Option<String>,
        searching: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let layout = self.cached_layout(ids.len());
        let current = self.keys.current(ids, window, cx);
        self.keys
            .reveal(&self.scroll, |at| (LIST_PAD + at as f32 * ROW, ROW));
        let ctx = Rc::new(RowContext {
            this: cx.entity(),
            profile,
            roles,
            selected,
            drag_selected,
            current,
            into,
            indicator: match &self.drop {
                Some(Drop::At { index, .. }) => Some(*index),
                _ => None,
            },
            count: ids.len(),
            searching,
            ids: ids.clone(),
            slide: self
                .slide
                .as_ref()
                .and_then(|(id, _, dy)| dy.map(|dy| (id.clone(), dy))),
        });
        div()
            .id("bookmarks-rows")
            .size_full()
            .px(px(LIST_PAD))
            .role(gpui::Role::List)
            .aria_label("Bookmarks")
            .track_focus(self.keys.focus())
            .on_key_down(cx.listener({
                let ids = ids.clone();
                move |this, event, window, cx| this.key(event, &ids, window, cx)
            }))
            .on_drag_move::<BookmarkDrag>(cx.listener({
                let ids = ids.clone();
                move |this, event: &DragMoveEvent<BookmarkDrag>, _, cx| {
                    this.drag_over_list(event, &ids, cx);
                }
            }))
            .child(virtual_list_shared(
                "bookmarks-list",
                layout,
                &self.scroll,
                move |range, _, cx| {
                    let host = ctx.this.read(cx).host.clone();
                    let visible: Vec<Option<(usize, Shown)>> = {
                        let b = host.store(cx);
                        range
                            .map(|i| {
                                i.checked_sub(1).and_then(|at| {
                                    ctx.ids
                                        .get(at)
                                        .and_then(|id| shown(b, id, ctx.searching))
                                        .map(|row| (at, row))
                                })
                            })
                            .collect()
                    };
                    visible
                        .into_iter()
                        .map(|row| match row {
                            Some((at, row)) => bookmark_row(&ctx, &host, at, &row, cx),
                            None => div().into_any_element(),
                        })
                        .collect()
                },
            ))
            .into_any_element()
    }
}

/// What every row draws with and acts on.
struct RowContext {
    this: Entity<BookmarksPage>,
    profile: String,
    roles: Roles,
    selected: Rc<HashSet<String>>,
    /// The selected rows in list order, shared by every selected row's drag payload.
    drag_selected: Rc<Vec<String>>,
    /// The row the keyboard is on.
    current: Option<usize>,
    into: Option<String>,
    indicator: Option<usize>,
    count: usize,
    searching: bool,
    ids: Rc<Vec<String>>,
    /// The row being dragged, and how far it has slid.
    slide: Option<(String, f32)>,
}

fn bookmark_row(
    ctx: &Rc<RowContext>,
    host: &Host,
    index: usize,
    row: &Shown,
    cx: &mut App,
) -> AnyElement {
    let r = &ctx.roles;
    let id: Rc<str> = row.id.as_str().into();
    let icon = if row.folder {
        div()
            .flex_none()
            .size(px(space::BLOCK))
            .flex()
            .items_center()
            .justify_center()
            .child(
                Icon::new("folder")
                    .size(TextRole::Body.size())
                    .color(ink(r.icon)),
            )
            .into_any_element()
    } else {
        page_favicon(
            host.as_ref(),
            &ctx.profile,
            &row.url,
            row.favicon.as_deref(),
            r,
            cx,
        )
    };
    let menu = {
        let (ctx, id) = (ctx.clone(), id.clone());
        move |cx: &mut App| {
            ctx.this.update(cx, |page, cx| {
                page.row_menu(&id, &ctx.ids, ctx.searching, cx);
            });
        }
    };
    let more = IconButton::new(
        SharedString::from(format!("bookmark-more-{id}")),
        "ellipsis",
        "More Actions",
        r,
    )
    .size(IconButtonSize::Small)
    .on_click({
        let menu = menu.clone();
        move |_, _, cx| {
            cx.stop_propagation();
            menu(cx);
        }
    });
    let is_selected = ctx.selected.contains(row.id.as_str());
    let drag = BookmarkDrag {
        ids: if is_selected {
            ctx.drag_selected.clone()
        } else {
            Rc::new(vec![row.id.clone()])
        },
    };
    let slid = ctx.slide.as_ref().filter(|(s, _)| **s == *id);
    let accent = ink(r.accent);
    let (above, below) = (
        ctx.indicator == Some(index),
        ctx.indicator == Some(ctx.count) && index + 1 == ctx.count,
    );
    let drawn = ListRow::new(
        SharedString::from(format!("bookmark-{id}")),
        row.title.clone(),
        r,
    )
    .name(if row.detail.is_empty() {
        row.title.clone()
    } else {
        format!("{}, {}", row.title, row.detail)
    })
    .role(gpui::Role::ListItem)
    .lead(icon)
    .when(!row.detail.is_empty(), |d| d.beside(row.detail.clone()))
    .selected(is_selected || slid.is_some())
    .current(ctx.current == Some(index))
    .aimed(ctx.into.as_deref() == Some(&*id))
    .control(more)
    .on_menu(move |_, cx| menu(cx))
    .on_click({
        let (ctx, id) = (ctx.clone(), id.clone());
        move |event, window, cx| {
            let m = event.modifiers();
            let opens = event.click_count() >= 2;
            ctx.this.update(cx, |page, cx| {
                window.focus(page.keys.focus(), cx);
                page.keys.put(&id, &ctx.ids);
                if opens {
                    return page.open(&id, OpenMode::Current, cx);
                }
                page.select_row(&ctx.ids, &id, m.secondary(cx), m.shift);
                cx.notify();
            });
        }
    })
    .dress({
        let (this, folder) = (ctx.this.clone(), row.folder);
        move |d| {
            let (pressed, opened) = (this.clone(), id.clone());
            d.on_mouse_up(MouseButton::Middle, move |_, _, cx| {
                if !folder {
                    this.update(cx, |page, cx| page.open(&opened, OpenMode::Background, cx));
                }
            })
            .on_mouse_down(MouseButton::Left, move |event, _, cx| {
                pressed.update(cx, |page, _| {
                    page.slide = Some((id.to_string(), event.position.y, None));
                });
            })
            .on_drag(drag, |_, _, _, cx| cx.new(|_| NoGhost))
            .when(above, |d| d.child(drop_line(accent).top(px(-1.))))
            .when(below, |d| d.child(drop_line(accent).bottom(px(-1.))))
        }
    });
    // Dragged, the row slides with the pointer over the others, a little see-through.
    match slid {
        Some((_, dy)) => {
            // As far as the list goes: past its ends the row would be cut away.
            let (first, last) = (index as f32, (ctx.count - 1 - index) as f32);
            let dy = dy.clamp(-first * ROW, last * ROW);
            let lifted = div()
                .relative()
                .top(px(dy))
                .rounded(px(corner::CONTROL))
                .bg(ink(r.panel))
                .opacity(0.85)
                .child(drawn);
            div()
                .h(px(ROW))
                .child(bay_widgets::lifted(lifted))
                .into_any_element()
        }
        None => drawn.into_any_element(),
    }
}

fn drop_line(accent: gpui::Rgba) -> gpui::Div {
    div()
        .absolute()
        .left(px(space::SMALL))
        .right(px(space::SMALL))
        .h(px(2.))
        .rounded_full()
        .bg(accent)
}
