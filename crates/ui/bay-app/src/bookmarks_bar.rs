//! The bookmarks bar under a pane's toolbar (bookmarks/BookmarksBar.tsx): the space's bar bookmarks, the ones that
//! don't fit behind a », Other Bookmarks at the end, and the menus they open. When it shows is
//! bay_runtime::bookmarks_bar's.

use bay_runtime::bookmarks_bar::{FolderEntry, folder_entries, roots, set_mode};
use bay_runtime::open::{FOLDER_CONFIRM_OVER, FolderMode, OpenMode, folder_urls, open_folder};
use bay_runtime::open::{open_mode_for, open_url};
use bay_state::store::BookmarkNode;
use bay_theme::Theme;
use bay_widgets::{Icon, MenuItem, color};
use gpui::{
    AnyElement, App, Context, Entity, MouseButton, Role, SharedString, Stateful, div, prelude::*,
    px,
};

use crate::app::{Shell, update_store};
use crate::prompts::{ConfirmOptions, PromptOptions};
use crate::window::BrowserWindow;

pub const HEIGHT: f32 = 30.;
const ITEM_HEIGHT: f32 = 24.;
const ITEM_MAX_WIDTH: f32 = 190.;
const OVERFLOW_WIDTH: f32 = 28.;

/// The bar over `tab_id`'s page. Items that don't fit stay laid out but unseen, so their widths stay known.
pub fn bar(
    view: &BrowserWindow,
    theme: &Theme,
    tab_id: &str,
    cx: &mut Context<BrowserWindow>,
) -> AnyElement {
    let shell = view.shell.clone();
    let window_id = view.id.clone();
    let (space_id, children, other, hide_import) = {
        let b = &shell.read(cx).store;
        let r = roots(b, &window_id);
        let children = r
            .bar
            .as_deref()
            .map(|bar| {
                b.bookmarks
                    .folder_children(bar)
                    .into_iter()
                    .cloned()
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let other = r
            .other
            .filter(|o| !b.bookmarks.folder_children(o).is_empty());
        let hide_import = b
            .settings
            .value("hideBookmarksBarImport")
            .and_then(serde_json::Value::as_bool)
            == Some(true);
        (r.space_id, children, other, hide_import)
    };
    let first_hidden = view.bookmarks_fit.get(tab_id).copied();
    let hidden: Vec<String> = first_hidden
        .map(|i| children.iter().skip(i).map(|n| n.id().to_owned()).collect())
        .unwrap_or_default();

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
        items = items.child(if hide_import {
            div()
                .ml(px(4.))
                .text_size(px(12.))
                .text_color(color(&theme.text_tertiary))
                .child("For quick access, place your bookmarks here on the bookmarks bar.")
                .into_any_element()
        } else {
            import_button(&shell, &window_id, theme)
        });
    } else {
        let row = children.iter().enumerate().map(|(i, node)| {
            let shown = first_hidden.is_none_or(|first| i < first);
            item(&shell, &window_id, &space_id, node, theme, cx)
                .when(!shown, |d| d.invisible())
                .into_any_element()
        });
        items = items.children(row.collect::<Vec<_>>());
        let (weak, tab) = (cx.entity().downgrade(), tab_id.to_owned());
        items = items.on_children_prepainted(move |bounds, _, cx| {
            let Some((row, rest)) = bounds.split_first() else {
                return;
            };
            let first = rest.iter().position(|b| b.right() > row.right() + px(0.5));
            let (weak, tab) = (weak.clone(), tab.clone());
            cx.defer(move |cx| {
                weak.update(cx, |view, cx| {
                    let fit = &mut view.bookmarks_fit;
                    if fit.get(&tab).copied() != first {
                        match first {
                            Some(i) => fit.insert(tab, i),
                            None => fit.remove(&tab),
                        };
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
        .px(px(8.))
        .flex()
        .items_center()
        .role(Role::Toolbar)
        .aria_label("Bookmarks")
        .on_mouse_down(MouseButton::Right, move |_, _, cx| {
            bar_menu(&menu_shell, &menu_window, &menu_space, None, cx);
        })
        .child(items)
        .when(!hidden.is_empty(), |d| {
            let (shell, w) = (shell.clone(), window_id.clone());
            d.child(
                button("bookmarks-more", theme)
                    .w(px(OVERFLOW_WIDTH))
                    .tooltip(bay_widgets::tooltip("More bookmarks"))
                    .aria_label("More bookmarks")
                    .child(
                        Icon::new("chevron.right.2")
                            .size(12.)
                            .color(color(&theme.icon)),
                    )
                    .on_click(move |_, _, cx| folder_menu(&shell, &w, &hidden, None, cx)),
            )
        })
        .when_some(other, |d, other| {
            let (shell, w) = (shell.clone(), window_id.clone());
            d.child(
                div()
                    .w(px(1.))
                    .h(px(14.))
                    .mx(px(6.))
                    .bg(color(&theme.divider)),
            )
            .child(
                button("bookmarks-other", theme)
                    .px(px(7.))
                    .gap(px(6.))
                    .child(folder_icon(theme))
                    .child("Other Bookmarks")
                    .on_click(move |_, _, cx| {
                        let ids = children_of(&shell, &other, cx);
                        folder_menu(&shell, &w, &ids, Some(&other), cx);
                    }),
            )
        })
        .into_any_element()
}

fn button(id: impl Into<gpui::ElementId>, theme: &Theme) -> Stateful<gpui::Div> {
    let (hover, pressed) = (color(&theme.toolbar_hover), color(&theme.toolbar_pressed));
    div()
        .id(id)
        .flex_none()
        .h(px(ITEM_HEIGHT))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.))
        .text_size(px(12.))
        .text_color(color(&theme.text_tab))
        .role(Role::Button)
        .hover(move |d| d.bg(hover))
        .active(move |d| d.bg(pressed))
}

fn folder_icon(theme: &Theme) -> AnyElement {
    div()
        .size(px(16.))
        .flex()
        .items_center()
        .justify_center()
        .child(Icon::new("folder").size(12.).color(color(&theme.icon)))
        .into_any_element()
}

/// A bookmark or folder on the bar (BarItem): a link opens as the click's modifiers say, a folder its menu.
fn item(
    shell: &Entity<Shell>,
    window_id: &str,
    space_id: &str,
    node: &BookmarkNode,
    theme: &Theme,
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
                || crate::sidebar::tab_icon::fallback(url, 14., theme),
                |image| {
                    gpui::img(image)
                        .size(px(14.))
                        .rounded(px(3.))
                        .into_any_element()
                },
            );
            let shown = if title.is_empty() { url } else { title };
            (icon, shown.clone(), format!("{title}\n{url}"))
        }
        BookmarkNode::Folder { title, .. } => (folder_icon(theme), title.clone(), title.clone()),
    };
    let base = button(SharedString::from(format!("bookmark:{id}")), theme)
        .max_w(px(ITEM_MAX_WIDTH))
        .px(px(7.))
        .gap(px(6.))
        .aria_label(SharedString::from(title.clone()))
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
fn import_button(shell: &Entity<Shell>, window_id: &str, theme: &Theme) -> AnyElement {
    let (open_shell, w) = (shell.clone(), window_id.to_owned());
    let (menu_shell, menu_window) = (shell.clone(), window_id.to_owned());
    button("bookmarks-import", theme)
        .px(px(7.))
        .gap(px(6.))
        .tooltip(bay_widgets::tooltip("Add bookmarks from another browser"))
        .child(
            Icon::new("rectangle.portrait.and.arrow.right")
                .size(12.)
                .color(color(&theme.icon)),
        )
        .child("Import bookmarks")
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

fn menu_items(entries: Vec<FolderEntry>) -> Vec<MenuItem> {
    entries
        .into_iter()
        .map(|entry| match entry {
            FolderEntry::Link { id, title } => {
                MenuItem::action(format!("open:{id}"), title).symbol("globe")
            }
            FolderEntry::Folder {
                title, children, ..
            } => MenuItem::submenu(title, menu_items(children)).symbol("folder"),
            FolderEntry::Empty => MenuItem::action("empty", "Empty").enabled(false),
            FolderEntry::Separator => MenuItem::separator(),
            FolderEntry::Action { id, title } => MenuItem::action(id, title),
        })
        .collect()
}

/// A folder's bookmarks, or the ones that don't fit, as a menu (openFolderMenu).
fn folder_menu(
    shell: &Entity<Shell>,
    window_id: &str,
    ids: &[String],
    folder: Option<&str>,
    cx: &mut App,
) {
    let entries = folder_entries(&shell.read(cx).store.bookmarks, ids, folder);
    crate::sidebar::menus::open_popup(
        shell,
        window_id,
        menu_items(entries),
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
            ("openAll", _, Some(id)) => open_all(shell, w, &id, FolderMode::Tabs, cx),
            ("openAllWindow", _, Some(id)) => open_all(shell, w, &id, FolderMode::Window, cx),
            ("openAllIncognito", _, Some(id)) => {
                open_all(shell, w, &id, FolderMode::Incognito, cx);
            }
            ("edit", _, Some(id)) => edit(shell, w, &space, Some(&id), None, None, cx),
            ("delete", _, Some(id)) => update_store(shell, cx, |b| b.remove_bookmark(&id)),
            ("addPage", _, _) => edit(shell, w, &space, None, parent.as_deref(), index, cx),
            ("addFolder", _, _) => {
                let options = PromptOptions::new("New Folder", "Create")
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
