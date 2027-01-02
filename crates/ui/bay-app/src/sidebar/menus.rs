//! The sidebar's menus (components/sidebar/contextMenus.ts, spaces/SpaceSwitcher.tsx, sidebar/NewMenu.tsx): a tab's,
//! a group's, a folder's, the space's, the sidebar's own and the + menu. Native menus at the pointer; the choice runs
//! on the store as one sidebar edit, so ⌘Z takes it back.

use bay_runtime::sharing::collections::CollectionSource;
use bay_runtime::window_requests::WindowRequest;
use bay_state::Browser;
use bay_state::store::{CreateWindow, GroupPatch, OpenPane, TabPatch, TabPlacement};
use bay_widgets::MenuItem;
use bay_widgets::tokens::GROUP_COLORS;
use gpui::{App, Entity};

use super::tab_title;
use crate::app::{Shell, SpaceEdit, update_store};

const CMD: &[&str] = &["command"];
const SHIFT_CMD: &[&str] = &["shift", "command"];
const OPT_CMD: &[&str] = &["option", "command"];
const CTRL_CMD: &[&str] = &["control", "command"];
const OPT_SHIFT_CMD: &[&str] = &["option", "shift", "command"];
const SHIFT_CTRL: &[&str] = &["shift", "control"];

/// Compact imperative builder for native context menus.
#[derive(Default)]
struct Menu(Vec<MenuItem>);

impl Menu {
    fn add(&mut self, id: &str, title: &str, sym: &str) {
        self.0.push(item(id, title, sym));
    }

    fn add_if(&mut self, cond: bool, id: &str, title: &str, sym: &str) {
        if cond {
            self.add(id, title, sym);
        }
    }

    fn en(&mut self, id: &str, title: &str, sym: &str, on: bool) {
        self.0.push(item(id, title, sym).enabled(on));
    }

    fn key(&mut self, id: &str, title: &str, sym: &str, on: bool, k: &str, mods: &[&str]) {
        self.0
            .push(item(id, title, sym).enabled(on).shortcut(k, mods));
    }

    fn tog(&mut self, id: &str, on: bool, t: (&str, &str), s: (&str, &str)) {
        self.0.push(toggle(id, on, t, s));
    }

    fn sub(&mut self, title: &str, sym: &str, items: Vec<MenuItem>) {
        if !items.is_empty() {
            self.0.push(MenuItem::submenu(title, items).symbol(sym));
        }
    }

    fn push(&mut self, item: MenuItem) {
        self.0.push(item);
    }

    fn sep(&mut self) {
        self.0.push(MenuItem::separator());
    }

    fn copy_links(&mut self, enabled: bool) {
        self.en("copy", "Copy All Links", "link", enabled);
        self.en(
            "copyMd",
            "Copy All Links as Markdown",
            "text.badge.checkmark",
            enabled,
        );
    }
}

fn item(id: &str, title: &str, symbol: &str) -> MenuItem {
    MenuItem::action(id, title).symbol(symbol)
}

fn toggle(id: &str, on: bool, t: (&str, &str), s: (&str, &str)) -> MenuItem {
    item(id, if on { t.0 } else { t.1 }, if on { s.0 } else { s.1 })
}

/// Resolve only the captured browser and revalidate its current space before applying a stale choice.
pub(crate) fn open_popup(
    shell: &Entity<Shell>,
    window_id: &str,
    items: Vec<MenuItem>,
    cx: &mut App,
    done: impl FnOnce(&Entity<Shell>, &str, String, &mut App) + 'static,
) {
    let cur = shell.read(cx);
    let (Some(parent), Some(origin)) = (cur.menu_parent(window_id), cur.window_handle(window_id))
    else {
        return;
    };
    let space = cur.store.windows.get(window_id).map(|w| w.space_id.clone());
    let (wid, weak) = (window_id.to_owned(), shell.downgrade());
    parent.show(items, cx, move |answer, cx| {
        let Ok(Some(choice)) = answer else { return };
        let Some(shell) = weak.upgrade() else { return };
        let cur = shell.read(cx);
        if cur.window_handle(&wid) != Some(origin)
            || cur.store.windows.get(&wid).map(|w| &w.space_id) != space.as_ref()
        {
            return;
        }
        done(&shell, &wid, choice, cx);
    });
}

fn tab_space(shell: &Entity<Shell>, tab_id: &str, cx: &App) -> Option<String> {
    shell
        .read(cx)
        .store
        .tabs
        .get(tab_id)
        .map(|t| t.space_id.clone())
}

/// Revalidates that every captured tab remains in the space it had at open time.
fn open_for_tabs(
    shell: &Entity<Shell>,
    window_id: &str,
    tabs: Vec<String>,
    items: Vec<MenuItem>,
    cx: &mut App,
    done: impl FnOnce(&Entity<Shell>, &str, Vec<String>, String, &mut App) + 'static,
) {
    let spaces: Vec<_> = tabs.iter().map(|id| tab_space(shell, id, cx)).collect();
    open_popup(
        shell,
        window_id,
        items,
        cx,
        move |shell, wid, choice, cx| {
            let stale = tabs
                .iter()
                .zip(&spaces)
                .any(|(id, s)| s.is_none() || tab_space(shell, id, cx) != *s);
            if !stale {
                done(shell, wid, tabs, choice, cx);
            }
        },
    );
}

/// Revalidates that a group or folder is still in the window's space.
fn open_in_window_space(
    shell: &Entity<Shell>,
    window_id: &str,
    space_of: impl Fn(&Browser) -> Option<&String> + 'static,
    items: Vec<MenuItem>,
    cx: &mut App,
    done: impl FnOnce(&Entity<Shell>, &str, String, &mut App) + 'static,
) {
    open_popup(
        shell,
        window_id,
        items,
        cx,
        move |shell, wid, choice, cx| {
            let b = &shell.read(cx).store;
            if space_of(b).is_some_and(|s| b.windows.get(wid).is_some_and(|w| w.space_id == *s)) {
                done(shell, wid, choice, cx);
            }
        },
    );
}

/// Runs the choice as one sidebar edit of the window.
fn edit(shell: &Entity<Shell>, wid: &str, cx: &mut App, f: impl FnOnce(&mut Browser, &str)) {
    let w = wid.to_owned();
    update_store(shell, cx, |b| b.record_sidebar_edit(Some(&w), |b| f(b, &w)));
}

fn new_folder_in(
    b: &mut Browser,
    w: &str,
    ids: &[String],
    parent: Option<&str>,
    space: Option<&str>,
) -> Option<String> {
    crate::feature_metrics::new_folder(b, w, ids, "New Folder", parent, space, None)
}

/// The folders a tab or folder can move into, and New Folder.
fn folder_submenu(b: &Browser, window_id: &str, except: Option<&str>) -> MenuItem {
    let space = b
        .windows
        .get(window_id)
        .map(|w| w.space_id.clone())
        .unwrap_or_default();
    let mut items: Vec<_> = b
        .pinned_folders
        .values()
        .filter(|f| f.space_id == space && Some(f.id.as_str()) != except)
        .map(|f| MenuItem::action(format!("folder:{}", f.id), f.name.clone()).symbol("folder"))
        .collect();
    if !items.is_empty() {
        items.push(MenuItem::separator());
    }
    items.push(item("folder:new", "New Folder", "folder.badge.plus"));
    MenuItem::submenu("Move to Folder", items).symbol("folder")
}

fn copy_tab_links(shell: &Entity<Shell>, ids: &[String], md: bool, trim: bool, cx: &mut App) {
    let b = &shell.read(cx).store;
    let text = ids
        .iter()
        .filter_map(|id| b.tabs.get(id))
        .filter(|t| !t.url.is_empty())
        .map(|t| {
            if md {
                format!("- [{}]({})", tab_title(t), t.url)
            } else {
                t.url.clone()
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    crate::site::copy_text(
        if trim {
            text.trim_start_matches("- ")
        } else {
            &text
        },
        cx,
    );
}

fn share_collection(shell: &Entity<Shell>, wid: &str, src: CollectionSource, cx: &mut App) {
    crate::sharing::share_collection(&crate::library_host::host(shell), wid, src, cx);
}

fn open_space_sheet(shell: &Entity<Shell>, wid: &str, space: String, at_look: bool, cx: &mut App) {
    let window = wid.to_owned();
    shell.update(cx, |shell, cx| {
        shell.sheets.space = Some(SpaceEdit {
            window,
            space: Some(space),
            at_look,
        });
        shell.changed(cx);
    });
}

fn unpinned_view_tabs(b: &Browser, window_id: &str) -> Vec<String> {
    b.view_tab_ids(window_id, None)
        .into_iter()
        .filter(|id| b.tabs.get(id).is_some_and(|o| !o.pinned_page()))
        .collect()
}

/// A tab's menu (openTabMenu), or a selection's when the tab is part of one.
pub fn tab_menu(shell: &Entity<Shell>, window_id: &str, tab_id: &str, cx: &mut App) {
    let items = {
        let cur = shell.read(cx);
        let b = &cur.store;
        let Some(t) = b.tabs.get(tab_id) else { return };
        let selection = b.selection.get(window_id).cloned().unwrap_or_default();
        if selection.len() > 1 && selection.contains(&t.id) {
            return selection_menu(shell, window_id, selection, cx);
        }
        let away = bay_state::store::away_from_pin(t);
        let group = b
            .groups
            .values()
            .find(|g| g.tab_ids.contains(&t.id))
            .map(|g| g.id.clone());
        let split = b.split_of(&t.id).cloned();
        let active = b.active_tab_id(window_id, None);
        let current = active.as_deref() == Some(t.id.as_str());
        let private = bay_state::store::is_incognito_space(&t.space_id);
        let private_win = b.windows.get(window_id).is_some_and(|w| w.incognito);
        let list = unpinned_view_tabs(b, window_id);
        let at = list.iter().position(|id| id == &t.id);
        let (above, below) = (
            at.is_some_and(|i| i > 0) && !t.pinned_page(),
            at.is_some_and(|i| i + 1 < list.len()) && !t.pinned_page(),
        );
        let others = list.iter().any(|id| id != &t.id);
        let folder = t.is_row().then(|| t.folder_id.clone()).flatten();
        let has_page = !t.url.is_empty();

        let mut spaces: Vec<_> = b
            .space_order
            .iter()
            .filter_map(|id| b.spaces.get(id))
            .map(|s| {
                MenuItem::action(format!("space:{}", s.id), s.name.clone())
                    .checked(s.id == t.space_id)
                    .enabled(s.id != t.space_id)
            })
            .collect();
        spaces.push(MenuItem::separator());
        spaces.push(item("space:new", "New Space…", "plus"));
        let groups: Vec<_> = b
            .groups
            .values()
            .filter(|g| g.space_id == t.space_id && Some(&g.id) != group.as_ref())
            .map(|g| MenuItem::action(format!("group:{}", g.id), b.group_label(g)))
            .collect();
        let windows: Vec<_> = b
            .window_order
            .iter()
            .filter(|w| {
                *w != window_id
                    && b.windows
                        .get(*w)
                        .is_some_and(|w| !w.incognito && !w.is_small())
            })
            .map(|w| MenuItem::action(format!("window:{w}"), b.window_title(w)))
            .collect();

        let mut more = Menu::default();
        if !t.pinned_page() {
            more.tog(
                "keep",
                t.kept == Some(true),
                ("Don’t Keep Tab", "Keep Tab"),
                ("anchor", "anchor"),
            );
        }
        more.add_if(
            t.custom_title.is_some(),
            "resetName",
            "Reset Name",
            "arrow.counterclockwise",
        );
        more.add_if(
            t.custom_icon.is_some(),
            "resetIcon",
            "Reset Icon",
            "arrow.counterclockwise",
        );
        more.key(
            "copyMd",
            "Copy URL as Markdown",
            "m.square",
            has_page,
            "c",
            OPT_SHIFT_CMD,
        );
        more.add_if(
            split.is_some() && !private && !private_win,
            "shareSplit",
            "Share Split View…",
            "square.and.arrow.up",
        );
        more.sep();
        more.en(
            "siteControls",
            "Site Controls",
            "slider.horizontal.3",
            has_page,
        );
        more.push(
            toggle(
                "mute",
                t.muted,
                ("Unmute Site", "Mute Site"),
                ("speaker.wave.2", "speaker.slash"),
            )
            .enabled(has_page),
        );
        more.sep();
        if !t.pinned_page() {
            if group.is_some() {
                more.add("ungroup", "Remove from Group", "folder.badge.minus");
            } else {
                more.key(
                    "newGroup",
                    "New Group with Tab",
                    "plus.rectangle.on.rectangle",
                    true,
                    "n",
                    CTRL_CMD,
                );
            }
            more.sub("Move to Group", "rectangle.stack", groups);
        }
        more.sep();
        more.key(
            "window:new",
            "Move to New Window",
            "macwindow.on.rectangle",
            !private,
            "n",
            OPT_SHIFT_CMD,
        );
        if !private {
            more.sub("Move to Window", "macwindow", windows);
        }
        more.en(
            "copyToWindow",
            "Open Copy in New Window",
            "macwindow.badge.plus",
            has_page,
        );
        if !private && has_page && bay_core::input::space_routes::link_domain(&t.url).is_some() {
            let dest = bay_runtime::links_pane::rule_spaces(b)
                .into_iter()
                .map(|(id, name)| MenuItem::action(format!("copy-space:{id}"), name))
                .collect();
            more.push(MenuItem::submenu("Open Copy in Space", dest).symbol("square.stack.3d.up"));
        }
        more.sep();
        more.key(
            "closeOthers",
            "Close Other Tabs",
            "xmark.square",
            others,
            "w",
            OPT_CMD,
        );
        more.en("closeAbove", "Close Tabs Above", "arrow.up", above);

        let mut m = Menu::default();
        if t.pinned_page() {
            m.key(
                "backToPin",
                "Back to Pinned URL",
                "arrow.uturn.backward",
                away,
                "\r",
                CMD,
            );
            m.en("replacePin", "Replace Pin with Current Page", "pin", away);
            let can_key = bay_runtime::shortcuts::pins::eligible(b, t)
                && bay_runtime::shortcuts::pins::public_window(b, window_id);
            m.add_if(can_key, "assignShortcut", "Assign Shortcut…", "keyboard");
            m.sep();
        }
        m.push(
            toggle(
                "pinRow",
                t.is_row(),
                ("Unpin Tab", "Pin Tab"),
                ("pin.slash", "pin"),
            )
            .shortcut("d", SHIFT_CMD),
        );
        m.tog(
            "essential",
            t.pinned,
            ("Remove from Favorites", "Add to Favorites"),
            ("square.grid.2x2", "square.grid.2x2"),
        );
        m.push(folder_submenu(b, window_id, folder.as_deref()));
        m.add_if(
            folder.is_some(),
            "leaveFolder",
            "Remove from Folder",
            "folder.badge.minus",
        );
        m.push(
            MenuItem::submenu("Move to Space", spaces)
                .symbol("square.stack.3d.up")
                .enabled(!private),
        );
        m.sep();
        m.key("copy", "Copy URL", "link", has_page, "c", SHIFT_CMD);
        if bay_platform::capabilities::CURRENT.share_sheet {
            m.en(
                "share",
                "Share…",
                "square.and.arrow.up",
                crate::site::shared_url(t).is_some(),
            );
        }
        m.key("rename", "Rename…", "pencil", true, "r", CTRL_CMD);
        m.add("duplicate", "Duplicate", "plus.square.on.square");
        let can_split = !current
            && active.is_some()
            && !split
                .as_ref()
                .is_some_and(|s| active.as_ref().is_some_and(|a| s.tab_ids.contains(a)));
        m.add_if(
            can_split,
            "split",
            "Split with Current Tab",
            "rectangle.split.2x1",
        );
        if split.is_some() {
            m.key(
                "unsplit",
                "Remove from Split View",
                "rectangle.split.2x1.slash",
                true,
                "-",
                SHIFT_CTRL,
            );
        }
        if has_page && bay_state::model::internal_page_of(t.destination()).is_none() {
            let asleep = cur.is_asleep(tab_id);
            let resources = vec![
                item("keepAwake", "Keep Awake", "sun.max")
                    .checked(cur.lifecycle.kept_awake.contains(tab_id)),
                if asleep {
                    item("wake", "Wake Tab", "sunrise")
                } else {
                    item("sleep", "Put Tab to Sleep", "moon").enabled(cur.may_sleep(tab_id, false))
                },
            ];
            m.push(
                MenuItem::submenu(cur.resource_status(tab_id), resources).symbol(if asleep {
                    "moon"
                } else {
                    "sun.max"
                }),
            );
        }
        m.push(MenuItem::submenu("More", more.0).symbol("ellipsis.circle"));
        m.0.extend(crate::plugins::tab_menu_items());
        m.sep();
        m.key("close", "Close Tab", "xmark", true, "w", CMD);
        m.en("closeBelow", "Close Tabs Below", "arrow.down", below);
        m.0
    };
    let opened_at = shell
        .read(cx)
        .menu_parent(window_id)
        .and_then(|p| p.point());
    open_for_tabs(
        shell,
        window_id,
        vec![tab_id.to_owned()],
        items,
        cx,
        move |shell, wid, ids, choice, cx| {
            let tab = &ids[0];
            if crate::plugins::run_choice(
                wid,
                &choice,
                crate::plugins::Source::TabMenu,
                Some(tab),
                cx,
            ) {
                return;
            }
            match choice.as_str() {
                "rename" => return begin_rename_in(shell, wid, &format!("t:{tab}"), cx),
                "copy" | "copyMd" => {
                    return copy_tab_links(shell, &ids, choice == "copyMd", true, cx);
                }
                "share" => return crate::site::share_tab(shell, wid, tab, opened_at, cx),
                "assignShortcut" => {
                    let b = &shell.read(cx).store;
                    if bay_runtime::shortcuts::pins::public_window(b, wid)
                        && bay_runtime::shortcuts::pins::row(b, tab).is_some()
                    {
                        let (host, id) = (crate::settings_host::host(shell, cx), tab.clone());
                        crate::settings::open_then(
                            &host,
                            Some("shortcuts"),
                            None,
                            cx,
                            move |v, _, cx| {
                                v.assign_pin_shortcut(id, cx);
                            },
                        );
                    }
                    return;
                }
                "backToPin" => return crate::prompts::pin_home(tab, wid, cx),
                "siteControls" => {
                    let (w, id) = (wid.to_owned(), tab.clone());
                    update_store(shell, cx, |b| b.activate(&id, Some(&w)));
                    return crate::site::open_controls(shell, tab, cx);
                }
                "shareSplit" => {
                    if let Some(split) = shell.read(cx).store.split_of(tab).map(|s| s.id.clone()) {
                        share_collection(shell, wid, CollectionSource::Split(split), cx);
                    }
                    return;
                }
                "sleep" | "wake" | "keepAwake" => {
                    return shell.update(cx, |shell, cx| {
                        match choice.as_str() {
                            "keepAwake" => shell.toggle_keep_awake(tab, wid),
                            "wake" => shell.store.activate(tab, Some(wid)),
                            _ => shell.put_to_sleep(tab),
                        }
                        shell.changed(cx);
                    });
                }
                _ => {}
            }
            if let Some(space) = choice.strip_prefix("space:") {
                return crate::prompts::move_tab_to_space(tab, space, wid, cx);
            }
            edit(shell, wid, cx, |b, w| {
                if let Some(space) = choice.strip_prefix("copy-space:") {
                    if let Some(src) = b.tabs.get(tab)
                        && !bay_state::store::is_incognito_space(&src.space_id)
                        && !bay_state::store::is_incognito_space(space)
                        && b.spaces.contains_key(space)
                        && bay_core::input::space_routes::link_domain(&src.url).is_some()
                    {
                        let new = bay_state::store::NewTab {
                            url: Some(src.url.clone()),
                            space_id: Some(space.to_owned()),
                            ..Default::default()
                        };
                        b.new_tab(w, new);
                    }
                    return;
                }
                if matches!(choice.as_str(), "essential" | "pinRow")
                    || choice.starts_with("folder:")
                {
                    b.bring_favorites(w, &ids);
                }
                match choice.as_str() {
                    "replacePin" => {
                        let url = b.tabs.get(tab).map(|t| t.url.clone());
                        b.set_pinned_url(tab, url.as_deref());
                    }
                    "pinRow" => b.pin_rows(&ids, !b.tabs.get(tab).is_some_and(|t| t.is_row())),
                    "essential" => b.toggle_pin(tab),
                    "leaveFolder" => {
                        let parent = b
                            .tabs
                            .get(tab)
                            .and_then(|t| t.folder_id.as_deref())
                            .and_then(|f| b.pinned_folders.get(f))
                            .and_then(|f| f.parent_id.clone());
                        b.place_tabs(
                            &ids,
                            TabPlacement {
                                row: Some(true),
                                folder_id: parent,
                                ..Default::default()
                            },
                        );
                    }
                    "keep" => {
                        let kept = b.tabs.get(tab).is_some_and(|t| t.kept == Some(true));
                        b.update_tab(
                            tab,
                            TabPatch {
                                kept: Some((!kept).then_some(true)),
                                ..Default::default()
                            },
                            None,
                        );
                    }
                    "resetName" => b.update_tab(
                        tab,
                        TabPatch {
                            custom_title: Some(None),
                            ..Default::default()
                        },
                        None,
                    ),
                    "resetIcon" => b.update_tab(
                        tab,
                        TabPatch {
                            custom_icon: Some(None),
                            ..Default::default()
                        },
                        None,
                    ),
                    "mute" => b.set_site_muted(tab, !b.tabs.get(tab).is_some_and(|t| t.muted)),
                    "ungroup" => b.remove_tabs_from_group(&ids),
                    "newGroup" => {
                        b.create_group(&ids, None, None, None);
                    }
                    "window:new" => {
                        b.move_tabs_to_window(&ids, None);
                    }
                    "copyToWindow" => {
                        if let Some(t) = b.tabs.get(tab).cloned() {
                            let priv_sp = bay_state::store::is_incognito_space(&t.space_id);
                            b.create_window(CreateWindow {
                                incognito: priv_sp,
                                space_id: (!priv_sp).then_some(t.space_id),
                                url: Some(t.url),
                                ..Default::default()
                            });
                        }
                    }
                    "closeOthers" | "closeAbove" | "closeBelow" => {
                        let list = unpinned_view_tabs(b, w);
                        let at = list.iter().position(|id| id == tab).unwrap_or(0);
                        let closing: Vec<String> = match choice.as_str() {
                            "closeAbove" => list[..at].to_vec(),
                            "closeBelow" => list
                                .get(at + 1..)
                                .map(<[String]>::to_vec)
                                .unwrap_or_default(),
                            _ => list.into_iter().filter(|id| id != tab).collect(),
                        };
                        b.close_other_tabs(&closing);
                    }
                    "duplicate" => {
                        b.duplicate_tab(tab);
                    }
                    "split" => {
                        let pane = OpenPane {
                            tab_id: Some(tab.clone()),
                            ..Default::default()
                        };
                        let _ = crate::feature_metrics::split(b, "sidebar", w, pane);
                    }
                    "unsplit" => b.remove_tab_from_split(tab),
                    "close" => bay_runtime::sidebar::close_tab_target(b, w, tab),
                    other => {
                        if let Some(group) = other.strip_prefix("group:") {
                            b.add_tabs_to_group(group, &ids);
                        } else if let Some(target) = other.strip_prefix("window:") {
                            b.move_tabs_to_window(&ids, Some(target));
                        } else if let Some(folder) = other.strip_prefix("folder:") {
                            if folder == "new" {
                                new_folder_in(b, w, &ids, None, None);
                            } else {
                                let place = TabPlacement {
                                    row: Some(true),
                                    folder_id: Some(folder.to_owned()),
                                    ..Default::default()
                                };
                                b.place_tabs(&ids, place);
                            }
                        }
                    }
                }
            });
        },
    );
}

/// A selection's menu (openMultiMenu).
fn selection_menu(shell: &Entity<Shell>, window_id: &str, ids: Vec<String>, cx: &mut App) {
    let count = ids.len();
    let private = shell
        .read(cx)
        .store
        .windows
        .get(window_id)
        .is_some_and(|w| w.incognito);
    let mut m = Menu::default();
    m.add(
        "group",
        &format!("New Group with {count} Tabs"),
        "plus.rectangle.on.rectangle",
    );
    m.add("pinRows", &format!("Pin {count} Tabs"), "pin");
    m.en(
        "split",
        "Open in Split View",
        "rectangle.split.2x1",
        (2..=bay_state::store::MAX_SPLIT_PANES).contains(&count),
    );
    if !private {
        m.add("window", "Move to New Window", "macwindow.on.rectangle");
    }
    m.add("copy", "Copy URLs", "link");
    if !private {
        m.add("share", "Share Items…", "square.and.arrow.up");
    }
    m.sep();
    m.add(
        "close",
        &bay_runtime::desktop_text::close_tabs("desktop.close", count),
        "xmark",
    );
    open_for_tabs(
        shell,
        window_id,
        ids,
        m.0,
        cx,
        |shell, wid, ids, choice, cx| {
            match choice.as_str() {
                "copy" => return copy_tab_links(shell, &ids, false, false, cx),
                "share" => {
                    return share_collection(shell, wid, CollectionSource::Selection(ids), cx);
                }
                _ => {}
            }
            edit(shell, wid, cx, |b, w| {
                if matches!(choice.as_str(), "group" | "pinRows" | "split") {
                    b.bring_favorites(w, &ids);
                }
                match choice.as_str() {
                    "group" => {
                        b.create_group(&ids, None, None, None);
                    }
                    "pinRows" => b.pin_rows(&ids, true),
                    "split" => {
                        if let Some(split) = b.create_split(&ids, "horizontal")
                            && let Some(first) = b
                                .splits
                                .get(&split)
                                .and_then(|s| s.tab_ids.first().cloned())
                        {
                            b.activate(&first, Some(w));
                        }
                    }
                    "window" => {
                        b.move_tabs_to_window(&ids, None);
                    }
                    "close" => b.close_tabs(&ids),
                    _ => {}
                }
                b.set_selection(w, &[]);
            });
        },
    );
}

/// A group's menu (openGroupMenu).
pub fn group_menu(shell: &Entity<Shell>, window_id: &str, group_id: &str, cx: &mut App) {
    let items = {
        let b = &shell.read(cx).store;
        let Some(g) = b.groups.get(group_id) else {
            return;
        };
        let mut colors = vec![
            MenuItem::action("color:", "Neutral").checked(g.color.is_none()),
            MenuItem::separator(),
        ];
        colors.extend(GROUP_COLORS.iter().map(|(id, name, hex)| {
            MenuItem::action(format!("color:{id}"), *name)
                .swatch(&format!("#{hex:06X}"))
                .checked(g.color.as_deref() == Some(*id))
        }));
        let mut m = Menu::default();
        m.add("rename", "Rename…", "character.cursor.ibeam");
        m.push(MenuItem::submenu("Color", colors).symbol("paintpalette"));
        m.sep();
        m.key("newTab", "New Tab in Group", "plus", true, "t", OPT_CMD);
        m.tog(
            "pin",
            g.pinned,
            ("Unpin Group", "Pin Group"),
            ("pin.slash", "pin"),
        );
        m.tog(
            "collapse",
            g.collapsed,
            ("Expand Group", "Collapse Group"),
            ("chevron.down", "chevron.up"),
        );
        m.sep();
        m.copy_links(true);
        m.sep();
        for (id, title, sym) in [
            ("ungroup", "Ungroup", "folder.badge.minus"),
            ("bookmarkBar", "Move to Bookmarks Bar", "bookmark"),
            ("close", "Close Group", "xmark"),
            ("delete", "Delete Group", "trash"),
        ] {
            m.add(id, title, sym);
        }
        m.0
    };
    let (group, check) = (group_id.to_owned(), group_id.to_owned());
    open_in_window_space(
        shell,
        window_id,
        move |b| b.groups.get(&check).map(|g| &g.space_id),
        items,
        cx,
        move |shell, wid, choice, cx| {
            match choice.as_str() {
                "rename" => return begin_rename_in(shell, wid, &format!("g:{group}"), cx),
                "copy" | "copyMd" => {
                    let ids = shell
                        .read(cx)
                        .store
                        .groups
                        .get(&group)
                        .map(|g| g.tab_ids.clone())
                        .unwrap_or_default();
                    return copy_tab_links(shell, &ids, choice == "copyMd", false, cx);
                }
                "newTab" => {
                    let w = wid.to_owned();
                    return update_store(shell, cx, |b| b.open_new_tab_panel(&w, Some(&group)));
                }
                _ => {}
            }
            edit(shell, wid, cx, |b, _| {
                let g = b.groups.get(&group).cloned();
                let mut patch = GroupPatch::default();
                match choice.as_str() {
                    "pin" => {
                        patch.pinned = Some(!g.as_ref().is_some_and(|g| g.pinned));
                        b.update_group(&group, patch);
                    }
                    "collapse" => {
                        patch.collapsed = Some(!g.as_ref().is_some_and(|g| g.collapsed));
                        b.update_group(&group, patch);
                    }
                    "ungroup" => b.ungroup(&group),
                    "bookmarkBar" => b.move_group_to_bookmarks_bar(&group),
                    "close" => b.close_group(&group),
                    "delete" => b.delete_group(&group),
                    other => {
                        if let Some(color) = other.strip_prefix("color:") {
                            patch.color = Some((!color.is_empty()).then(|| color.to_owned()));
                            b.update_group(&group, patch);
                        }
                    }
                }
            });
        },
    );
}

/// A folder's menu (openFolderMenu).
pub fn folder_menu(shell: &Entity<Shell>, window_id: &str, folder_id: &str, cx: &mut App) {
    let items = {
        let b = &shell.read(cx).store;
        let Some(f) = b.pinned_folders.get(folder_id) else {
            return;
        };
        let members = !b.folder_tab_ids(folder_id, true).is_empty();
        let depth = bay_state::store::folder_depth(&b.pinned_folders, folder_id);
        let private = bay_state::store::is_incognito_space(&f.space_id)
            || b.windows.get(window_id).is_some_and(|w| w.incognito);
        let mut m = Menu::default();
        m.tog(
            "collapse",
            f.collapsed,
            ("Open Folder", "Close Folder"),
            ("folder", "folder.fill"),
        );
        m.add("rename", "Rename…", "character.cursor.ibeam");
        if f.icon.is_some() {
            m.add("resetIcon", "Reset Icon", "arrow.counterclockwise");
        }
        m.sep();
        m.en(
            "newFolder",
            "New Folder Inside",
            "folder.badge.plus",
            depth < bay_state::store::MAX_FOLDER_DEPTH,
        );
        m.push(folder_submenu(b, window_id, Some(folder_id)));
        if f.parent_id.is_some() {
            m.add("moveOut", "Move Out of Folder", "folder.badge.minus");
        }
        m.copy_links(members);
        if !private {
            m.en("share", "Share Folder…", "square.and.arrow.up", members);
            m.0.extend(crate::sharing::folders::menu_items(folder_id, cx));
        }
        m.sep();
        m.add("delete", "Remove Folder", "trash");
        m.0
    };
    let (folder, check) = (folder_id.to_owned(), folder_id.to_owned());
    open_in_window_space(
        shell,
        window_id,
        move |b| b.pinned_folders.get(&check).map(|f| &f.space_id),
        items,
        cx,
        move |shell, wid, choice, cx| {
            match choice.as_str() {
                "rename" => return begin_rename_in(shell, wid, &format!("f:{folder}"), cx),
                "share" => {
                    return share_collection(shell, wid, CollectionSource::Folder(folder), cx);
                }
                shared if shared.starts_with("shared:") => {
                    return crate::sharing::folders::run_menu(
                        &crate::library_host::host(shell),
                        wid,
                        &folder,
                        shared,
                        cx,
                    );
                }
                "copy" | "copyMd" => {
                    let ids = shell.read(cx).store.folder_tab_ids(&folder, true);
                    return copy_tab_links(shell, &ids, choice == "copyMd", false, cx);
                }
                _ => {}
            }
            edit(shell, wid, cx, |b, w| {
                let f = b.pinned_folders.get(&folder).cloned();
                match choice.as_str() {
                    "collapse" => b.update_pinned_folder(
                        &folder,
                        None,
                        None,
                        Some(!f.as_ref().is_some_and(|f| f.collapsed)),
                    ),
                    "resetIcon" => b.update_pinned_folder(&folder, None, Some(None), None),
                    "newFolder" => {
                        new_folder_in(b, w, &[], Some(&folder), None);
                    }
                    "moveOut" => {
                        let grand = f
                            .and_then(|f| f.parent_id)
                            .and_then(|p| b.pinned_folders.get(&p))
                            .and_then(|p| p.parent_id.clone());
                        b.move_pinned_folder(&folder, None, Some(grand.as_deref()));
                    }
                    "delete" => b.delete_pinned_folder(&folder),
                    other => {
                        if let Some(target) = other.strip_prefix("folder:") {
                            let parent = if target == "new" {
                                new_folder_in(b, w, &[], None, None)
                            } else {
                                Some(target.to_owned())
                            };
                            b.move_pinned_folder(&folder, None, Some(parent.as_deref()));
                        }
                    }
                }
            });
        },
    );
}

/// The space's menu (SpaceSwitcher.tsx, its title's ellipsis).
pub fn space_menu(shell: &Entity<Shell>, window_id: &str, space_id: &str, cx: &mut App) {
    let b = &shell.read(cx).store;
    let more_than_one = b.space_order.len() > 1;
    let can_copy = b
        .windows
        .get(window_id)
        .is_some_and(|w| !w.incognito && !w.is_small());
    let mut m = Menu::default();
    for (id, title, sym) in [
        ("rename", "Rename…", "character.cursor.ibeam"),
        ("icon", "Change Icon…", "face.smiling"),
        ("look", "Edit Theme…", "paintpalette"),
        ("overview", "All Spaces…", "square.grid.2x2"),
    ] {
        m.add(id, title, sym);
    }
    m.en(
        "space-copy",
        "Save Pins as Folder…",
        "folder.badge.plus",
        can_copy,
    );
    m.add("space-export", "Export Space…", "square.and.arrow.up");
    m.add("space-import", "Import Space…", "square.and.arrow.down");
    m.sep();
    m.add("newFolder", "New Folder", "folder.badge.plus");
    m.push(crate::live::menus::new_folder_item());
    m.push(MenuItem::submenu(
        "Export Pinned Tabs",
        vec![
            MenuItem::action("export:html", "This Space as Bookmarks…"),
            MenuItem::action("export:all", "All Spaces as Bookmarks…").enabled(more_than_one),
            MenuItem::action("export:json", "This Space as JSON…"),
        ],
    ));
    m.sep();
    m.add("settings", "Settings…", "gearshape");
    m.en("delete", "Delete Space…", "trash", more_than_one);
    let space = space_id.to_owned();
    open_popup(shell, window_id, m.0, cx, move |shell, wid, choice, cx| {
        let space_id = space.as_str();
        if !shell.read(cx).store.spaces.contains_key(space_id) {
            return;
        }
        if choice.starts_with("export:") {
            return crate::library::export_pinned(
                &crate::library_host::host(shell),
                wid,
                space_id,
                &choice,
                cx,
            );
        }
        if choice.starts_with("live:") {
            update_store(shell, cx, |b| {
                crate::feature_metrics::switch(b, "sidebar", wid, space_id)
            });
            let shown = shell.read(cx).store.window_showing(wid, space_id);
            crate::live::menus::run_new_folder(&crate::live::host(cx), &shown, &choice, cx);
            return;
        }
        match choice.as_str() {
            "space-copy" => super::space_copy::open(shell, wid, space_id, None, cx),
            "space-export" | "space-import" => super::portable::open(
                shell,
                wid,
                (choice == "space-export").then_some(space_id),
                cx,
            ),
            "overview" => shell.update(cx, |shell, cx| {
                shell.requests.ask(wid, WindowRequest::Overview);
                shell.changed(cx);
            }),
            "settings" => crate::settings_host::open(shell, Some("spaces"), Some(space_id), cx),
            "icon" => crate::space_panel_host::open_icon(shell, wid, space_id, cx),
            "rename" | "look" => open_space_sheet(shell, wid, space, choice == "look", cx),
            "delete" => crate::prompts::delete_space(shell, wid, &space, cx),
            "newFolder" => edit(shell, wid, cx, |b, w| {
                crate::feature_metrics::switch(b, "sidebar", w, &space);
                let shown = b.window_showing(w, &space);
                new_folder_in(b, &shown, &[], None, Some(&space));
            }),
            _ => {}
        }
    });
}

/// The sidebar's own menu, on its empty room (openSidebarMenu).
pub fn sidebar_menu(shell: &Entity<Shell>, window_id: &str, cx: &mut App) {
    let cur = shell.read(cx);
    let b = &cur.store;
    let Some(window) = b.windows.get(window_id) else {
        return;
    };
    let view = b.view_tab_ids(window_id, None);
    let muted = !view.is_empty()
        && view
            .iter()
            .all(|id| b.tabs.get(id).is_some_and(|t| t.muted));
    let mut m = Menu::default();
    m.key("newTab", "New Tab", "plus", true, "t", CMD);
    if let Some(synced) = crate::sync::menu::for_window(shell, window_id, cx) {
        m.push(synced);
    }
    m.key(
        "search",
        "Search Tabs…",
        "magnifyingglass",
        true,
        "a",
        SHIFT_CMD,
    );
    m.sep();
    let inactive = bay_runtime::cleanup::inactive_label(b, window_id);
    m.key(
        "clean",
        &inactive,
        "wand.and.stars",
        b.clean_up_hours(&window.space_id).is_some(),
        "k",
        OPT_CMD,
    );
    m.en(
        "duplicates",
        "Review duplicates…",
        "square.stack",
        !b.duplicate_groups(window_id, &window.space_id).is_empty(),
    );
    m.add("tidy", "Group tabs", "rectangle.stack");
    m.tog(
        "mute",
        muted,
        ("Unmute All Tabs", "Mute All Tabs"),
        ("speaker.wave.2", "speaker.slash"),
    );
    m.key("closeAll", "Close All Tabs", "xmark", true, "k", SHIFT_CMD);
    m.sep();
    m.add("newFolder", "New Folder", "folder.badge.plus");
    m.push(crate::live::menus::new_folder_item());
    if !window.incognito {
        let mut unfinished: Vec<_> = view
            .iter()
            .filter_map(|id| {
                let tab = b.tabs.get(id)?;
                let pct = cur.reading_percent(id, true);
                (pct > 0).then_some((tab, pct))
            })
            .collect();
        unfinished.sort_by(|(a, _), (b, _)| b.last_active_at.0.total_cmp(&a.last_active_at.0));
        m.sep();
        for (tab, pct) in unfinished.into_iter().take(3) {
            let title: String = tab_title(tab).chars().take(44).collect();
            m.add(
                &format!("reading:{}", tab.id),
                &format!("Continue Reading · {title} ({pct}%)"),
                "book",
            );
        }
        m.push(
            item("readingProgress", "Remember Reading Progress", "book")
                .checked(cur.reading.enabled()),
        );
        m.sep();
        m.add("theme", "Edit Theme…", "paintpalette");
    }
    open_popup(shell, window_id, m.0, cx, move |shell, wid, choice, cx| {
        if crate::sync::menu::open(shell, wid, &choice, cx)
            || crate::live::menus::run_new_folder(&crate::live::host(cx), wid, &choice, cx)
        {
            return;
        }
        if let Some(id) = choice.strip_prefix("reading:") {
            let cur = shell.read(cx);
            if cur.reading_percent(id, true) > 0
                && cur.store.view_tab_ids(wid, None).iter().any(|t| t == id)
            {
                update_store(shell, cx, |b| b.activate(id, Some(wid)));
            }
            return;
        }
        match choice.as_str() {
            "readingProgress" => {
                shell.read(cx).toggle_reading();
                cx.refresh_windows();
            }
            "newTab" => {
                let w = wid.to_owned();
                update_store(shell, cx, |b| b.open_new_tab_panel(&w, None));
            }
            "search" => update_store(shell, cx, |b| b.open_search_tabs(wid)),
            "theme" => {
                if let Some(space) = shell
                    .read(cx)
                    .store
                    .windows
                    .get(wid)
                    .map(|w| w.space_id.clone())
                {
                    open_space_sheet(shell, wid, space, true, cx);
                }
            }
            "tidy" => crate::tidy::tidy_tabs(wid, cx),
            "clean" => shell.update(cx, |shell, _| {
                shell.request_archive(wid, bay_state::model::CleanupSource::Inactive, None);
            }),
            "duplicates" => super::overflow::duplicates(shell, wid, None, cx),
            _ => edit(shell, wid, cx, |b, w| match choice.as_str() {
                "mute" => {
                    let view = b.view_tab_ids(w, None);
                    b.set_muted(&view, !muted);
                }
                "closeAll" => {
                    let all: Vec<_> = b
                        .view_tab_ids(w, None)
                        .into_iter()
                        .filter(|id| !b.in_pinned_container(id))
                        .collect();
                    b.close_tabs(&all);
                }
                "newFolder" => {
                    new_folder_in(b, w, &[], None, None);
                }
                _ => {}
            }),
        }
    });
}

/// Renaming a row from a menu: the window's view starts it.
fn begin_rename_in(shell: &Entity<Shell>, window_id: &str, key: &str, cx: &mut App) {
    shell.update(cx, |shell, cx| {
        shell
            .requests
            .ask(window_id, WindowRequest::Rename(key.to_owned()));
        shell.changed(cx);
    });
}
