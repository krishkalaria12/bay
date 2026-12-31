//! The bookmarks bar under a pane's toolbar (bookmarks/BookmarksBar.tsx): the space's bar bookmarks, the ones that
//! don't fit behind a », Other Bookmarks at the end, and the menus they open. When it shows is
//! bay_runtime::bookmarks_bar's. The whole bar is one stop for Tab; the arrows move along it.

use std::cell::RefCell;
use std::collections::HashMap;

use bay_runtime::bookmarks_bar::{
    FitKey, FolderEntry, folder_children_prefix, folder_entries, folder_has_children,
    overflow_child_ids, plan_bar, reconcile_fit, roots, set_mode, sync_stop_map,
};
use bay_runtime::open::{FOLDER_CONFIRM_OVER, FolderMode, OpenMode, folder_urls, open_folder};
use bay_runtime::open::{open_mode_for, open_url};
use bay_state::store::BookmarkNode;
use bay_theme::Theme;
use bay_theme::design::{Roles, TextRole, corner, space};
use bay_widgets::ui::{ButtonSize, Ring, focus_ring, ink, text, typed};
use bay_widgets::{Icon, MenuItem};
use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, KeyDownEvent, MouseButton, Role, SharedString,
    Stateful, Window, div, prelude::*, px,
};

use crate::app::{Shell, update_store};
use crate::prompts::{ConfirmOptions, PromptOptions};
use crate::window::BrowserWindow;

pub const HEIGHT: f32 = 30.;
const ITEM_HEIGHT: f32 = ButtonSize::Small.height();
const ITEM_MAX_WIDTH: f32 = 190.;
const ICON: f32 = 14.;
const DIVIDER: f32 = 14.;

/// The buttons that aren't a bookmark's, by their ids.
const MORE: &str = "bookmarks-more";
const OTHER: &str = "bookmarks-other";
const IMPORT: &str = "bookmarks-import";

thread_local! {
    /// Each bar's keyboard, by its tab.
    static KEYBOARDS: RefCell<HashMap<String, Keyboard>> = RefCell::default();
}

/// A bar's keyboard: its buttons' focus, and the button Tab stops at.
#[derive(Default)]
struct Keyboard {
    buttons: HashMap<String, FocusHandle>,
    stop: Option<String>,
}

/// The bar's buttons that show, in order, with their focus. Tab stops at one: where the arrows were last, else the
/// first.
struct Stops {
    order: Vec<(String, FocusHandle)>,
    index: HashMap<String, usize>,
}

impl Stops {
    fn new(shell: &Entity<Shell>, tab_id: &str, shown: Vec<String>, cx: &App) -> Self {
        let tabs = &shell.read(cx).store.tabs;
        KEYBOARDS.with_borrow_mut(|bars| {
            bars.retain(|id, _| tabs.contains_key(id));
            let bar = bars.entry(tab_id.to_owned()).or_default();
            let (stop, index) =
                sync_stop_map(&mut bar.buttons, bar.stop.as_deref(), &shown, || {
                    cx.focus_handle()
                });
            let order = shown
                .into_iter()
                .enumerate()
                .map(|(at, id)| {
                    let focus = bar.buttons[&id].clone();
                    (id, focus.tab_stop(at == stop))
                })
                .collect();
            Self { order, index }
        })
    }

    fn of(&self, id: &str) -> Option<&FocusHandle> {
        self.index.get(id).map(|&at| &self.order[at].1)
    }

    /// Moves along the bar with the arrows, Home and End.
    fn key(&self, tab_id: &str, event: &KeyDownEvent, window: &mut Window, cx: &mut App) {
        let last = self.order.len().saturating_sub(1);
        let at = self.order.iter().position(|(_, f)| f.is_focused(window));
        let m = event.keystroke.modifiers;
        let Some(at) = at.filter(|_| !(m.platform || m.control || m.alt || m.shift)) else {
            return;
        };
        let to = match event.keystroke.key.as_str() {
            "left" => at.saturating_sub(1),
            "right" => (at + 1).min(last),
            "home" => 0,
            "end" => last,
            _ => return,
        };
        cx.stop_propagation();
        let (id, focus) = &self.order[to];
        KEYBOARDS.with_borrow_mut(|bars| {
            if let Some(bar) = bars.get_mut(tab_id) {
                bar.stop = Some(id.clone());
            }
        });
        window.focus(focus, cx);
    }
}

/// The bar over `tab_id`'s page. Builds only the bounded prefix that can fit in `pane_width`, and
/// only the visible prefix once settled, keeping off-screen bookmarks out of layout and icon caches.
pub fn bar(
    view: &BrowserWindow,
    theme: &Theme,
    tab_id: &str,
    pane_width: f32,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    let shell = view.shell.clone();
    let window_id = view.id.clone();
    let fit_state = view.bookmarks_fit.get(tab_id);
    let (
        space_id,
        bar_id,
        bookmarks_rev,
        font,
        plan,
        children,
        has_more_beyond_built,
        other,
        hide_import,
        url,
    ) = {
        let b = &shell.read(cx).store;
        let r = roots(b, &window_id);
        let other = r.other.filter(|o| folder_has_children(&b.bookmarks, o));
        let bookmarks_rev = b.bookmarks.rev();
        let style = bay_theme::window_style(b, Some(&window_id));
        let font = style
            .font
            .as_deref()
            .or_else(|| b.settings.str("interfaceFont").filter(|f| !f.is_empty()));
        let bar_ref = r.bar.as_deref().unwrap_or("");
        let plan = plan_bar(
            fit_state,
            bar_ref,
            bookmarks_rev,
            other.is_some(),
            pane_width,
            font,
        );
        let (children, has_more_beyond_built) = match r.bar.as_deref() {
            Some(bar) => {
                let (prefix, more) = folder_children_prefix(&b.bookmarks, bar, plan.build_limit);
                (prefix.into_iter().cloned().collect::<Vec<_>>(), more)
            }
            None => (Vec::new(), false),
        };
        let hide_import = b
            .settings
            .value("hideBookmarksBarImport")
            .and_then(serde_json::Value::as_bool)
            == Some(true);
        let url = b.tabs.get(tab_id).map(|t| t.url.clone());
        let font_owned = font.map(str::to_owned);
        (
            r.space_id,
            r.bar.unwrap_or_default(),
            bookmarks_rev,
            font_owned,
            plan,
            children,
            has_more_beyond_built,
            other,
            hide_import,
            url,
        )
    };
    let r = &crate::site::toolbar_roles(theme, url.as_deref().unwrap_or_default());
    let first_hidden = plan.first_hidden;
    let has_hidden = first_hidden.is_some_and(|i| i < children.len() || has_more_beyond_built);
    let visible_count = first_hidden.map_or(children.len(), |i| i.min(children.len()));
    let importing = children.is_empty() && !hide_import;
    let shown = children
        .iter()
        .take(visible_count)
        .map(|node| node.id().to_owned())
        .chain(importing.then(|| IMPORT.to_owned()))
        .chain(has_hidden.then(|| MORE.to_owned()))
        .chain(other.is_some().then(|| OTHER.to_owned()))
        .collect();
    let stops = Stops::new(&shell, tab_id, shown, cx);

    let mut items = div()
        .relative()
        .flex_1()
        .min_w_0()
        .h(px(ITEM_HEIGHT))
        .flex()
        .items_center()
        .overflow_hidden()
        // The row's own bounds, first, for what fits.
        .child(div().absolute().inset_0());
    if children.is_empty() {
        items = items.child(if importing {
            import_button(&shell, &window_id, stops.of(IMPORT), r)
        } else {
            text(
                TextRole::Support,
                r.text_faint,
                "For quick access, place your bookmarks here on the bookmarks bar.",
            )
            .ml(px(space::TIGHT))
            .into_any_element()
        });
    } else {
        let built_count = children.len();
        let row = children.iter().enumerate().map(|(i, node)| {
            let shown = i < visible_count;
            item(
                &shell,
                &window_id,
                &space_id,
                node,
                stops.of(node.id()),
                (theme, r),
                cx,
            )
            .when(!shown, |d| d.invisible())
            .into_any_element()
        });
        items = items.children(row.collect::<Vec<_>>());
        let (weak, tab, bar_key) = (cx.entity().downgrade(), tab_id.to_owned(), bar_id.clone());
        let has_other = other.is_some();
        items = items.on_children_prepainted(move |bounds, _, cx| {
            let Some((row, rest)) = bounds.split_first() else {
                return;
            };
            let overflow = rest.iter().position(|b| b.right() > row.right() + px(0.5));
            let Some(update) = reconcile_fit(
                plan,
                || {
                    FitKey::new(
                        &bar_key,
                        bookmarks_rev,
                        has_other,
                        pane_width,
                        font.as_deref(),
                    )
                },
                built_count,
                has_more_beyond_built,
                overflow,
            ) else {
                return;
            };
            let (weak, tab) = (weak.clone(), tab.clone());
            cx.defer(move |cx| {
                weak.update(cx, |view, cx| {
                    let tabs = &view.shell.read(cx).store.tabs;
                    view.bookmarks_fit.retain(|id, _| tabs.contains_key(id));
                    view.bookmarks_fit.insert(tab, update.next);
                    if update.notify {
                        cx.notify();
                    }
                })
                .ok();
            });
        });
    }

    let (menu_shell, menu_window, menu_space) =
        (shell.clone(), window_id.clone(), space_id.clone());
    div()
        .id("bookmarks-bar")
        .flex_none()
        .h(px(HEIGHT))
        .px(px(space::SMALL))
        .flex()
        .items_center()
        .role(Role::Toolbar)
        .aria_label("Bookmarks")
        .on_mouse_down(MouseButton::Right, move |_, _, cx| {
            bar_menu(&menu_shell, &menu_window, &menu_space, None, cx);
        })
        .child(items)
        .when(has_hidden, |d| {
            let focus = stops.of(MORE);
            let skip = first_hidden.unwrap_or(0);
            let (shell, w, bar_folder) = (shell.clone(), window_id.clone(), bar_id.clone());
            d.child(
                button(MORE, "More Bookmarks", focus, r)
                    .tooltip(bay_widgets::tooltip("More Bookmarks"))
                    .child(symbol("chevron.right.2", r))
                    .on_click(move |_, _, cx| {
                        let ids =
                            overflow_child_ids(&shell.read(cx).store.bookmarks, &bar_folder, skip);
                        folder_menu(&shell, &w, &ids, None, cx);
                    }),
            )
        })
        .when_some(other, |d, other| {
            let (shell, w) = (shell.clone(), window_id.clone());
            d.child(
                div()
                    .w(px(1.))
                    .h(px(DIVIDER))
                    .mx(px(space::LABEL))
                    .bg(ink(r.separator)),
            )
            .child(
                button(OTHER, "Other Bookmarks", stops.of(OTHER), r)
                    .child(symbol("folder", r))
                    .child("Other Bookmarks")
                    .on_click(move |_, _, cx| {
                        let ids = children_of(&shell, &other, cx);
                        folder_menu(&shell, &w, &ids, Some(&other), cx);
                    }),
            )
        })
        .on_key_down({
            let tab = tab_id.to_owned();
            move |event, window, cx| stops.key(&tab, event, window, cx)
        })
        .into_any_element()
}

/// A button on the bar. `focus` is its place in the bar's keyboard, while it shows.
fn button(
    id: impl Into<gpui::ElementId>,
    name: impl Into<SharedString>,
    focus: Option<&FocusHandle>,
    r: &Roles,
) -> Stateful<gpui::Div> {
    let (hover, pressed) = (ink(r.control), ink(r.control_pressed));
    typed(div().id(id), TextRole::Support)
        .flex_none()
        .h(px(ITEM_HEIGHT))
        .px(px(space::LABEL))
        .flex()
        .items_center()
        .justify_center()
        .gap(px(space::LABEL))
        .rounded(px(corner::SMALL))
        .text_color(ink(r.text))
        .role(Role::Button)
        .aria_label(name.into())
        .hover(move |d| d.bg(hover))
        .active(move |d| d.bg(pressed))
        .when_some(focus, |d, focus| {
            d.track_focus(focus)
                .keyboard_click_on_key_down()
                .on_focus_visible_paint(focus_ring(Ring::Within(corner::SMALL), r))
        })
}

fn symbol(name: &'static str, r: &Roles) -> AnyElement {
    div()
        .size(px(ICON))
        .flex()
        .items_center()
        .justify_center()
        .child(
            Icon::new(name)
                .size(TextRole::Support.size())
                .color(ink(r.icon)),
        )
        .into_any_element()
}

/// A bookmark or folder on the bar (BarItem): a link opens as the click's modifiers say, a folder its menu.
fn item(
    shell: &Entity<Shell>,
    window_id: &str,
    space_id: &str,
    node: &BookmarkNode,
    focus: Option<&FocusHandle>,
    (theme, r): (&Theme, &Roles),
    cx: &mut App,
) -> Stateful<gpui::Div> {
    let id = node.id().to_owned();
    let (icon, title, tooltip) = match node {
        BookmarkNode::Url {
            title,
            url,
            favicon,
            ..
        } => {
            let icon = crate::sidebar::rows::page_icon(
                shell,
                space_id,
                url,
                favicon.as_deref(),
                theme.dark,
                cx,
            )
            .map_or_else(
                || crate::sidebar::tab_icon::fallback(url, ICON, theme),
                |image| {
                    gpui::img(image)
                        .size(px(ICON))
                        .rounded(px(corner::MARK))
                        .into_any_element()
                },
            );
            if title.is_empty() {
                (icon, url.clone(), url.clone())
            } else {
                (icon, title.clone(), format!("{title}\n{url}"))
            }
        }
        BookmarkNode::Folder { title, .. } => (symbol("folder", r), title.clone(), title.clone()),
    };
    let key = SharedString::from(format!("bookmark:{id}"));
    let base = button(key, title.clone(), focus, r)
        .max_w(px(ITEM_MAX_WIDTH))
        .tooltip(bay_widgets::tooltip(tooltip))
        .child(icon)
        .child(div().min_w_0().truncate().child(title));
    let menu = {
        let (shell, w, space, id) = (
            shell.clone(),
            window_id.to_owned(),
            space_id.to_owned(),
            id.clone(),
        );
        move |_: &gpui::MouseDownEvent, _: &mut gpui::Window, cx: &mut App| {
            cx.stop_propagation();
            bar_menu(&shell, &w, &space, Some(&id), cx);
        }
    };
    let base = base.on_mouse_down(MouseButton::Right, menu);
    let (shell, w) = (shell.clone(), window_id.to_owned());
    match node {
        BookmarkNode::Url { url, .. } => {
            let (middle_shell, middle_w, middle_url) = (shell.clone(), w.clone(), url.clone());
            let url = url.clone();
            base.on_click(move |event, _, cx| {
                let m = event.modifiers();
                let mode = open_mode_for(m.secondary(cx), m.shift, m.alt, false);
                open(&shell, &w, &url, mode, cx);
            })
            .on_mouse_up(MouseButton::Middle, move |_, _, cx| {
                open(
                    &middle_shell,
                    &middle_w,
                    &middle_url,
                    OpenMode::Background,
                    cx,
                );
            })
        }
        BookmarkNode::Folder { .. } => base.on_click(move |_, _, cx| {
            let ids = children_of(&shell, &id, cx);
            folder_menu(&shell, &w, &ids, Some(&id), cx);
        }),
    }
}

/// With nothing on the bar: Import bookmarks, which its menu can hide (ImportButton).
fn import_button(
    shell: &Entity<Shell>,
    window_id: &str,
    focus: Option<&FocusHandle>,
    r: &Roles,
) -> AnyElement {
    let (open_shell, w) = (shell.clone(), window_id.to_owned());
    let (menu_shell, menu_window) = (shell.clone(), window_id.to_owned());
    button(IMPORT, "Import Bookmarks", focus, r)
        .tooltip(bay_widgets::tooltip("Add bookmarks from another browser"))
        .child(symbol("rectangle.portrait.and.arrow.right", r))
        .child("Import Bookmarks")
        .on_click(move |_, _, cx| run_command(&open_shell, &w, "importBrowserData", cx))
        .on_mouse_down(MouseButton::Right, move |_, _, cx| {
            cx.stop_propagation();
            let items = vec![MenuItem::action("hide", "Hide Import Bookmarks Button")];
            crate::sidebar::menus::open_popup(
                &menu_shell,
                &menu_window,
                items,
                cx,
                |shell, _, _, cx| {
                    update_store(shell, cx, |b| {
                        b.update_settings([(
                            "hideBookmarksBarImport".to_owned(),
                            serde_json::json!(true),
                        )]);
                    });
                },
            );
        })
        .into_any_element()
}

fn children_of(shell: &Entity<Shell>, folder: &str, cx: &App) -> Vec<String> {
    shell
        .read(cx)
        .store
        .bookmarks
        .nodes
        .get(folder)
        .map(|f| f.children().to_vec())
        .unwrap_or_default()
}

fn open(shell: &Entity<Shell>, window_id: &str, url: &str, mode: OpenMode, cx: &mut App) {
    if crate::feature_metrics::counted(&shell.read(cx).store, window_id) {
        crate::diagnostics::hit("bookmarks_bar_opened");
    }
    update_store(shell, cx, |b| open_url(b, url, Some(window_id), mode));
}

fn run_command(shell: &Entity<Shell>, window_id: &str, command: &str, cx: &mut App) {
    shell.update(cx, |shell, cx| {
        crate::commands::run_for_window(shell, window_id, command, cx);
    });
}

/// Opens every link in the folder, asking first for a big one.
fn open_all(shell: &Entity<Shell>, window_id: &str, folder: &str, mode: FolderMode, cx: &mut App) {
    let count = folder_urls(&shell.read(cx).store, folder).len();
    let (shell, w, folder) = (shell.clone(), window_id.to_owned(), folder.to_owned());
    let go = move |cx: &mut App| {
        update_store(&shell, cx, |b| open_folder(b, &folder, Some(&w), mode));
    };
    if count > FOLDER_CONFIRM_OVER {
        let options = ConfirmOptions::new(
            &format!("Open {count} tabs?"),
            "This folder has a lot of bookmarks.",
            "Open All",
        )
        .within(window_id);
        crate::prompts::when_confirmed(options, cx, go);
    } else {
        go(cx);
    }
}

fn menu_items(entries: Vec<FolderEntry>, folder: Option<&str>, copy: bool) -> Vec<MenuItem> {
    let mut items: Vec<_> = entries
        .into_iter()
        .map(|entry| match entry {
            FolderEntry::Link { id, title } => {
                MenuItem::action(format!("open:{id}"), title).symbol("globe")
            }
            FolderEntry::Folder {
                id,
                title,
                children,
            } => MenuItem::submenu(title, menu_items(children, Some(&id), copy)).symbol("folder"),
            FolderEntry::Empty => MenuItem::action("empty", "Empty").enabled(false),
            FolderEntry::Separator => MenuItem::separator(),
            FolderEntry::Action { id, title } => MenuItem::action(id, title),
        })
        .collect();
    if let Some(id) = folder
        && copy
    {
        items.push(MenuItem::separator());
        items.push(MenuItem::action(
            format!("spaceCopy:{id}"),
            "Copy to New Space…",
        ));
    }
    items
}

/// A folder's bookmarks, or the ones that don't fit, as a menu (openFolderMenu).
fn folder_menu(
    shell: &Entity<Shell>,
    window_id: &str,
    ids: &[String],
    folder: Option<&str>,
    cx: &mut App,
) {
    let b = &shell.read(cx).store;
    let entries = folder_entries(&b.bookmarks, ids, folder);
    let copy = b
        .windows
        .get(window_id)
        .is_some_and(|w| !w.incognito && !w.is_small());
    let folder = folder.filter(|id| {
        b.bookmarks
            .nodes
            .get(*id)
            .is_some_and(|n| n.parent_id().is_some())
    });
    crate::sidebar::menus::open_popup(
        shell,
        window_id,
        menu_items(entries, folder, copy),
        cx,
        |shell, w, choice, cx| {
            let Some((action, id)) = choice.split_once(':') else {
                return;
            };
            match action {
                "open" => {
                    let url = match shell.read(cx).store.bookmarks.nodes.get(id) {
                        Some(BookmarkNode::Url { url, .. }) => url.clone(),
                        _ => return,
                    };
                    open(shell, w, &url, OpenMode::Current, cx);
                }
                "spaceCopy" => {
                    let space =
                        bay_runtime::bookmarks_page::bookmark_space_id(&shell.read(cx).store, w);
                    crate::sidebar::space_copy::open(shell, w, &space, Some(id), cx);
                }
                "openAll" => open_all(shell, w, id, FolderMode::Tabs, cx),
                "openAllWindow" => open_all(shell, w, id, FolderMode::Window, cx),
                "openAllIncognito" => open_all(shell, w, id, FolderMode::Incognito, cx),
                _ => {}
            }
        },
    );
}

/// The bar's menu, on a bookmark, a folder or the bar itself (openBarMenu).
fn bar_menu(
    shell: &Entity<Shell>,
    window_id: &str,
    space_id: &str,
    node_id: Option<&str>,
    cx: &mut App,
) {
    let b = &shell.read(cx).store;
    let node = node_id.and_then(|id| b.bookmarks.nodes.get(id)).cloned();
    let mode = b.settings.str("bookmarksBar").unwrap_or("never").to_owned();
    let mut items = match &node {
        Some(BookmarkNode::Url { .. }) => vec![
            MenuItem::action("tab", "Open in New Tab"),
            MenuItem::action("window", "Open in New Window"),
            MenuItem::action("incognito", "Open in Incognito Window"),
            MenuItem::action("split", "Open in Split View"),
            MenuItem::separator(),
            MenuItem::action("edit", "Edit…"),
            MenuItem::action("copy", "Copy Link"),
            MenuItem::action("delete", "Delete"),
            MenuItem::separator(),
        ],
        Some(BookmarkNode::Folder { id, .. }) => {
            let links = b.bookmarks.folder_links(id).len();
            vec![
                MenuItem::action("openAll", format!("Open All ({links})")).enabled(links > 0),
                MenuItem::action("spaceCopy", "Copy to New Space…").enabled(
                    b.windows
                        .get(window_id)
                        .is_some_and(|w| !w.incognito && !w.is_small()),
                ),
                MenuItem::action("openAllWindow", "Open All in New Window").enabled(links > 0),
                MenuItem::action("openAllIncognito", "Open All in Incognito Window")
                    .enabled(links > 0),
                MenuItem::separator(),
                MenuItem::action("edit", "Rename…"),
                MenuItem::action("delete", "Delete"),
                MenuItem::separator(),
            ]
        }
        None => Vec::new(),
    };
    items.extend([
        MenuItem::action("addPage", "Add Page…"),
        MenuItem::action("addFolder", "Add Folder…"),
        MenuItem::separator(),
        MenuItem::action("manage", "Manage Bookmarks"),
        MenuItem::submenu(
            "Show Bookmarks Bar",
            vec![
                MenuItem::action("bar:always", "Always").checked(mode == "always"),
                MenuItem::action("bar:newTab", "On New Tab Only").checked(mode == "newTab"),
                MenuItem::action("bar:never", "Never").checked(mode == "never"),
            ],
        ),
    ]);
    // New bookmarks go after the one clicked, else at the bar's end.
    let parent = node
        .as_ref()
        .and_then(|n| n.parent_id().map(str::to_owned))
        .or_else(|| roots(b, window_id).bar);
    let index = node.as_ref().zip(parent.as_deref()).and_then(|(n, p)| {
        b.bookmarks
            .nodes
            .get(p)
            .and_then(|f| f.children().iter().position(|c| c == n.id()))
            .map(|i| i + 1)
    });
    let space = space_id.to_owned();
    crate::sidebar::menus::open_popup(shell, window_id, items, cx, move |shell, w, choice, cx| {
        let url = match &node {
            Some(BookmarkNode::Url { url, .. }) => Some(url.clone()),
            _ => None,
        };
        let id = node.as_ref().map(|n| n.id().to_owned());
        match (choice.as_str(), url, id) {
            ("tab", Some(url), _) => open(shell, w, &url, OpenMode::Foreground, cx),
            ("window", Some(url), _) => open(shell, w, &url, OpenMode::Window, cx),
            ("incognito", Some(url), _) => open(shell, w, &url, OpenMode::Incognito, cx),
            ("split", Some(url), _) => open(shell, w, &url, OpenMode::Split, cx),
            ("copy", Some(url), _) => {
                crate::site::copy_text(&bay_core::input::clean::clean_url(&url), cx);
            }
            ("spaceCopy", _, Some(id)) => {
                crate::sidebar::space_copy::open(shell, w, &space, Some(&id), cx);
            }
            ("openAll", _, Some(id)) => open_all(shell, w, &id, FolderMode::Tabs, cx),
            ("openAllWindow", _, Some(id)) => open_all(shell, w, &id, FolderMode::Window, cx),
            ("openAllIncognito", _, Some(id)) => {
                open_all(shell, w, &id, FolderMode::Incognito, cx);
            }
            ("edit", _, Some(id)) => edit(shell, w, &space, Some(&id), None, None, cx),
            ("delete", _, Some(id)) => update_store(shell, cx, |b| b.remove_bookmark(&id)),
            ("addPage", _, _) => edit(shell, w, &space, None, parent.as_deref(), index, cx),
            ("addFolder", _, _) => {
                let options = PromptOptions::new("New folder", "Create")
                    .placeholder("Folder name")
                    .within(w);
                let (space, parent) = (space.clone(), parent.clone());
                crate::prompts::prompt(options, cx, move |name, cx| {
                    if !name.is_empty() {
                        crate::prompts::change_store(cx, move |b| {
                            b.add_bookmark_folder(&space, &name, parent.as_deref(), index);
                        });
                    }
                });
            }
            ("manage", _, _) => run_command(shell, w, "manageBookmarks", cx),
            (other, _, _) => {
                if let Some(mode) = other.strip_prefix("bar:") {
                    update_store(shell, cx, |b| set_mode(b, mode));
                }
            }
        }
    });
}

/// The bookmark sheet: on a bookmark or folder, or to add one at `parent`/`index`.
fn edit(
    shell: &Entity<Shell>,
    window_id: &str,
    space_id: &str,
    id: Option<&str>,
    parent: Option<&str>,
    index: Option<usize>,
    cx: &mut App,
) {
    shell.update(cx, |shell, cx| {
        let mut request = bay_runtime::bookmark_dialog::edit_bookmark(
            &shell.store,
            id,
            Some(window_id),
            Some(space_id),
            parent,
            false,
        );
        if let Some(bay_runtime::bookmark_dialog::Dialog::Editor { index: at, .. }) =
            request.as_mut().map(|r| &mut r.dialog)
        {
            *at = index;
        }
        if request.is_some() {
            shell.bookmark_dialog = request;
            cx.notify();
        }
    });
}
