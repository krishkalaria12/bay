//! The menu bar, as the Mac app builds it (packages/desktop/macos/Menus.swift MainMenu.build). Every item is there; a
//! command the GPUI app doesn't run yet (crate::commands::runs) stays disabled. A command item's id is its command, or
//! `command|arg`; picking one queues it for crate::commands. Its states (enabled, checked, titles) follow the store.

use std::collections::BTreeMap;
use std::rc::Rc;

use bay_runtime::menu_lists::BookmarkMenus;
use bay_runtime::shortcuts::{Combo, combo_id, pins};
use bay_state::Browser;
use bay_widgets::{MenuItem, MenuState};
#[cfg(target_os = "macos")]
use bay_widgets::{set_menu_bar, update_menu_bar};
use futures::channel::mpsc::UnboundedSender;

use crate::app::Inbound;
use crate::commands;

const LEFT_ARROW: &str = "\u{F702}";
const RIGHT_ARROW: &str = "\u{F703}";
const UP_ARROW: &str = "\u{F700}";
const DOWN_ARROW: &str = "\u{F701}";
const PAGE_UP: &str = "\u{F72C}";
const PAGE_DOWN: &str = "\u{F72D}";
const F5: &str = "\u{F708}";
const F7: &str = "\u{F70A}";
const F12: &str = "\u{F70F}";
const BACKSPACE: &str = "\u{8}";

const CMD: &[&str] = &["command"];
const CMD_SHIFT: &[&str] = &["command", "shift"];
const CMD_OPT: &[&str] = &["command", "option"];
const CMD_CTRL: &[&str] = &["command", "control"];
const CMD_OPT_SHIFT: &[&str] = &["command", "option", "shift"];
const CTRL: &[&str] = &["control"];
const CTRL_SHIFT: &[&str] = &["control", "shift"];
const OPT_SHIFT: &[&str] = &["option", "shift"];

fn cmd(title: &str, command: &str) -> MenuItem {
    MenuItem::action(command, title)
}

fn cmd_arg(title: &str, command: &str, arg: &str) -> MenuItem {
    MenuItem::action(format!("{command}|{arg}"), title)
}

fn key(item: MenuItem, key: &str, modifiers: &[&str]) -> MenuItem {
    item.shortcut(key, modifiers)
}

fn std(title: &str, selector: &str) -> MenuItem {
    MenuItem::standard(title, selector)
}

/// What the dynamic submenus are built from: the spaces and the windows. Two compare by their shape (a window's title
/// changes with its page: it changes in place, as the commands' states do).
#[derive(Clone, Debug, Default)]
struct Dynamic {
    /// Whether this bar belongs to a Little Bay (small) window.
    small: bool,
    /// (id, name, current).
    spaces: Vec<(String, String, bool)>,
    /// (id, title).
    windows: Vec<(String, String)>,
    /// History's recently closed tabs and windows, and groups: (entry id, title).
    closed: Vec<(String, String)>,
    closed_groups: Vec<(String, String)>,
    /// Bookmarks' lists, for the focused window's space: shared while the bookmarks stay the same.
    bookmarks: Rc<BookmarkMenus>,
    /// Extensions' own items for the window in front: (id, name, icon).
    extensions: Vec<(String, String, String)>,
    /// The person's shortcuts (Settings › Shortcuts).
    shortcuts: bay_runtime::shortcuts::Overrides,
    pins: Vec<(String, Combo)>,
}

/// The bookmark menus last built, with the space and the bookmarks revision they were built from.
type BookmarkCache = Option<(String, u64, Rc<BookmarkMenus>)>;

impl Dynamic {
    /// The Mac bar's: the focused window's space, the front window's bookmarks and extensions.
    fn of(b: &Browser, cache: &mut BookmarkCache) -> Self {
        Self::build(b, cache, None)
    }

    /// One window's own bar: everything for `owner`, focused or not.
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    fn for_window(b: &Browser, cache: &mut BookmarkCache, owner: &str) -> Self {
        Self::build(b, cache, Some(owner))
    }

    fn build(b: &Browser, cache: &mut BookmarkCache, owner: Option<&str>) -> Self {
        let small = owner
            .and_then(|id| b.windows.get(id))
            .is_some_and(|w| w.is_small());
        let current = owner
            .or(b.ui.focused_window_id.as_deref())
            .and_then(|id| b.windows.get(id))
            .map(|w| w.space_id.clone());
        let spaces = b
            .space_order
            .iter()
            .filter_map(|id| b.spaces.get(id))
            .map(|s| {
                (
                    s.id.clone(),
                    s.name.clone(),
                    current.as_deref() == Some(&s.id),
                )
            })
            .collect();
        let windows = b
            .window_order
            .iter()
            .filter(|id| b.windows.get(*id).is_some_and(|w| !w.is_small()))
            .map(|id| (id.clone(), b.window_title(id)))
            .collect();
        let bookmarks = match owner {
            Some(id) => b.windows.contains_key(id).then(|| id.to_owned()),
            None => b.resolve_window_id(None),
        }
        .map(|id| bookmark_menus(b, &id, cache))
        .unwrap_or_default();
        Self {
            small,
            spaces,
            windows,
            closed: bay_runtime::menu_lists::recently_closed(b),
            closed_groups: bay_runtime::menu_lists::recently_closed_groups(b),
            bookmarks,
            extensions: owner.map_or_else(
                || crate::extensions::menu_bar_items(b),
                |id| crate::extensions::menu_bar_items_for_window(b, id),
            ),
            shortcuts: bay_runtime::shortcuts::overrides_of(b.settings.value("shortcuts")),
            pins: pins::bindings(b, owner.or(b.ui.focused_window_id.as_deref())),
        }
    }
}

impl Dynamic {
    fn same_bookmarks(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.bookmarks, &other.bookmarks) || self.bookmarks == other.bookmarks
    }

    fn same_windows(&self, other: &Self) -> bool {
        self.windows
            .iter()
            .map(|w| &w.0)
            .eq(other.windows.iter().map(|w| &w.0))
    }

    fn same_structure(&self, other: &Self) -> bool {
        self.small == other.small
            // The selection checkmarks are command states. Reinstalling the
            // native menu on each swipe delays the first settling frame.
            && self.spaces.iter().map(|(id, name, _)| (id, name))
                .eq(other.spaces.iter().map(|(id, name, _)| (id, name)))
            && self.extensions == other.extensions
            && self.shortcuts == other.shortcuts
            && self.pins == other.pins
    }
}

impl PartialEq for Dynamic {
    fn eq(&self, other: &Self) -> bool {
        self.closed == other.closed
            && self.closed_groups == other.closed_groups
            && self.same_structure(other)
            && self.same_windows(other)
            && self.same_bookmarks(other)
    }
}

/// The window's bookmark menus (bookmarkMenus), built again only when the bookmarks or the window's space changed.
fn bookmark_menus(b: &Browser, window_id: &str, cache: &mut BookmarkCache) -> Rc<BookmarkMenus> {
    let space = bay_runtime::bookmarks_page::bookmark_space_id(b, window_id);
    let rev = b.bookmarks.rev();
    if let Some((built_for, built_rev, menus)) = cache.as_ref()
        && *built_for == space
        && *built_rev == rev
    {
        return menus.clone();
    }
    let menus = Rc::new(bay_runtime::menu_lists::bookmark_menus(b, window_id));
    *cache = Some((space, rev, menus.clone()));
    menus
}

/// The Mac's one application menu, or each Windows/Linux browser window's own bar. Either way a bar's state
/// follows the window it acts in: the focused one on the Mac, its owner on Windows and Linux.
pub struct MenuBar {
    sender: UnboundedSender<Inbound>,
    #[cfg(target_os = "macos")]
    application: BarState,
    #[cfg(any(
        target_os = "windows",
        target_os = "linux",
        feature = "chromium-host-tests"
    ))]
    windows: BTreeMap<String, (crate::platform::menu_bar::NativeBar, BarState)>,
}

#[derive(Default)]
struct BarState {
    built: Option<Dynamic>,
    /// Every command id the built bar holds, sorted, for crate::commands::states.
    ids: Vec<String>,
    /// Each id's state as last sent, in `ids`' order; empty until sent.
    states: Vec<MenuState>,
    bookmarks: BookmarkCache,
    /// The Empty header can occur in both History and unopened bookmark folders.
    #[cfg(target_os = "macos")]
    bookmark_headers: Vec<String>,
}

/// Where a bar goes.
enum BarTarget<'a> {
    #[cfg(target_os = "macos")]
    Application(&'a UnboundedSender<Inbound>),
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    Window(&'a crate::platform::menu_bar::NativeBar),
}

/// The GPUI window each open browser window draws in.
pub type WindowHandles<'a> = &'a dyn Fn(&str) -> Option<gpui::AnyWindowHandle>;

impl MenuBar {
    pub fn new(sender: UnboundedSender<Inbound>) -> Self {
        Self {
            sender,
            #[cfg(target_os = "macos")]
            application: BarState::default(),
            #[cfg(any(
                target_os = "windows",
                target_os = "linux",
                feature = "chromium-host-tests"
            ))]
            windows: BTreeMap::new(),
        }
    }

    /// Where queued commands go (the app's inbound queue).
    pub fn sender(&self) -> UnboundedSender<Inbound> {
        self.sender.clone()
    }

    /// Follows the store: a bar is built again when its spaces or windows changed, and its commands' states change
    /// in place otherwise.
    pub fn refresh(&mut self, b: &Browser, app: &commands::AppFacts, handles: WindowHandles) {
        #[cfg(target_os = "macos")]
        {
            let _ = handles;
            let dynamic = Dynamic::of(b, &mut self.application.bookmarks);
            self.application
                .refresh(dynamic, b, app, BarTarget::Application(&self.sender));
        }
        #[cfg(any(target_os = "windows", target_os = "linux"))]
        {
            // A closed or replaced window's bar goes, and a new one is built for its replacement.
            self.windows.retain(|id, (native, _)| {
                b.windows.contains_key(id) && native.is_current(handles(id))
            });
            for id in &b.window_order {
                if !self.windows.contains_key(id)
                    && let Some(origin) = handles(id)
                    && let Some(native) =
                        crate::platform::menu_bar::NativeBar::capture(id, origin, {
                            let sender = self.sender.clone();
                            move |reply| {
                                let _ = sender.unbounded_send(Inbound::BarMenu(reply));
                            }
                        })
                {
                    self.windows
                        .insert(id.clone(), (native, BarState::default()));
                }
                if let Some((native, state)) = self.windows.get_mut(id) {
                    let dynamic = Dynamic::for_window(b, &mut state.bookmarks, id);
                    state.refresh(dynamic, b, app, BarTarget::Window(native));
                }
            }
        }
    }

    /// Runs a native bar's queued choice in the window whose bar offered it, while that bar and window are
    /// still the ones it was chosen in. Anything else drops it: it never moves to the focused window.
    #[cfg(any(
        target_os = "windows",
        target_os = "linux",
        feature = "chromium-host-tests"
    ))]
    pub fn run_reply(
        shell: &mut crate::app::Shell,
        reply: crate::platform::menu_bar::MenuReply,
        cx: &mut gpui::App,
    ) {
        let origin = shell.window_handle(&reply.window);
        let current = shell
            .menu
            .windows
            .get(&reply.window)
            .is_some_and(|(native, _)| native.accepts(&reply, origin));
        if current {
            commands::run_for_window(shell, &reply.window, &reply.id, cx);
        }
    }
}

impl BarState {
    // Closing a window can also change History, and focusing another window
    // can change the bookmark roots. Apply all three independently.
    #[cfg(target_os = "macos")]
    fn replace_dynamic(&mut self, dynamic: &Dynamic) -> bool {
        let Some(old) = self
            .built
            .as_ref()
            .filter(|old| old.same_structure(dynamic))
        else {
            return false;
        };
        let windows = !old.same_windows(dynamic);
        let history = old.closed != dynamic.closed || old.closed_groups != dynamic.closed_groups;
        let bookmarks = !old.same_bookmarks(dynamic);
        let folders = bookmarks && old.bookmarks.folders != dynamic.bookmarks.folders;
        let tabs = bay_runtime::desktop_text::label("settings.group.tabs");
        if windows {
            let items = with_shortcuts(move_to_window(dynamic), &dynamic.shortcuts);
            if !bay_widgets::replace_child_submenu(tabs, MOVE_TO_WINDOW, &items) {
                return false;
            }
            self.replace_ids("moveTabToWindow|", command_ids(&items));
        }
        if folders {
            let items = with_shortcuts(bookmark_to_folder(dynamic), &dynamic.shortcuts);
            if !bay_widgets::replace_child_submenu(tabs, ADD_TO_FOLDER, &items) {
                return false;
            }
            self.replace_ids("addBookmarkToFolder|", command_ids(&items));
        }
        if bookmarks {
            let mut items = with_shortcuts(bookmarks_menu(dynamic), &dynamic.shortcuts);
            let ids = command_ids(&items);
            self.bookmark_headers = defer_folders(&mut items);
            if !bay_widgets::replace_submenu(
                bay_runtime::desktop_text::label("settings.bookmarks"),
                &items,
            ) {
                return false;
            }
            self.replace_ids("openBookmark|", ids);
        }
        if history || bookmarks {
            // History and Bookmarks can both contain the disabled Empty header.
            // Refresh the union even when its only copy is in an unopened folder.
            let items = history_menu(dynamic);
            let ids = command_ids(&items);
            let mut headers = self.bookmark_headers.clone();
            headers.extend(ids.iter().filter(|id| id.starts_with("header|")).cloned());
            if history {
                let items = with_shortcuts(items, &dynamic.shortcuts);
                if !bay_widgets::replace_submenu(
                    bay_runtime::desktop_text::label("history.title"),
                    &items,
                ) {
                    return false;
                }
                self.replace_ids("restoreClosed|", ids);
            }
            headers.sort();
            headers.dedup();
            self.replace_ids("header|", headers);
        }
        if bookmarks {
            crate::diagnostics::hit("bookmark_menu_refreshes");
        }
        true
    }

    // Argument-bearing commands form a contiguous range in the sorted index.
    // Keep unrelated states, including the other copy of Move to New Window.
    #[cfg(target_os = "macos")]
    fn replace_ids(&mut self, prefix: &str, ids: Vec<String>) {
        let first = self.ids.partition_point(|id| id.as_str() < prefix);
        let count = self.ids[first..]
            .iter()
            .take_while(|id| id.starts_with(prefix))
            .count();
        let mut commands = ids;
        commands.retain(|id| {
            if id.starts_with(prefix) {
                return true;
            }
            if let Ok(i) = self.ids.binary_search(id) {
                self.states[i] = MenuState::default();
            }
            false
        });
        self.states.splice(
            first..first + count,
            std::iter::repeat_n(MenuState::default(), commands.len()),
        );
        self.ids.splice(first..first + count, commands);
    }

    fn refresh(
        &mut self,
        dynamic: Dynamic,
        b: &Browser,
        app: &commands::AppFacts,
        target: BarTarget<'_>,
    ) {
        if self.built.as_ref() != Some(&dynamic) {
            // A paused chord is deliberately uninstalled, so count the transition here.
            #[cfg(target_os = "macos")]
            let front = true;
            #[cfg(any(target_os = "windows", target_os = "linux"))]
            let front = matches!(&target, BarTarget::Window(native)
                if Some(native.id()) == b.ui.focused_window_id.as_deref());
            if front
                && pins::visible(b)
                && let Some(previous) = self.built.as_ref()
                && previous.pins != dynamic.pins
                && let Some(saved) = b.settings.value(pins::SETTING)
            {
                for (id, _) in &previous.pins {
                    if saved.get(id).is_some()
                        && id
                            .strip_prefix(pins::PREFIX)
                            .is_some_and(|tab| pins::row(b, tab).is_none())
                    {
                        crate::telemetry::record(
                            "pin_shortcut_result",
                            serde_json::json!({"outcome":"paused"}),
                        );
                    }
                }
            }
            match &target {
                #[cfg(target_os = "macos")]
                BarTarget::Application(sender) => {
                    if !self.replace_dynamic(&dynamic) {
                        let items = bar(&dynamic);
                        let mut items = with_shortcuts(items, &dynamic.shortcuts);
                        install_pins(&mut items, &dynamic.pins);
                        self.ids = command_ids(&items);
                        self.states.clear();
                        if let Some(bookmarks) = items
                            .iter_mut()
                            .find(|item| {
                                item.title == bay_runtime::desktop_text::label("settings.bookmarks")
                            })
                            .and_then(|item| item.children.as_mut())
                        {
                            self.bookmark_headers = defer_folders(bookmarks);
                        }
                        let sender = (*sender).clone();
                        set_menu_bar(&items, move |id| {
                            let _ = sender.unbounded_send(Inbound::Menu(id.to_owned()));
                        });
                    }
                }
                #[cfg(any(target_os = "windows", target_os = "linux"))]
                BarTarget::Window(native) => {
                    let items = bar(&dynamic);
                    let mut items = native_items(
                        items,
                        b.settings.value("shortcuts"),
                        cfg!(target_os = "linux"),
                        dynamic.small,
                    );
                    install_focus_cycle(&mut items);
                    install_pins(&mut items, &dynamic.pins);
                    self.ids = command_ids(&items);
                    self.states.clear();
                    native.set(&items);
                }
            }
            self.built = Some(dynamic.clone());
        }
        let mut states = match &target {
            #[cfg(target_os = "macos")]
            BarTarget::Application(_) => commands::states(b, app, &self.ids),
            #[cfg(any(target_os = "windows", target_os = "linux"))]
            BarTarget::Window(native) => {
                commands::states_for_window(b, app, &self.ids, native.id())
            }
        };
        // Every window has its item in Move to Window.
        for (id, title) in dynamic.windows {
            if let Ok(at) = self.ids.binary_search(&format!("moveTabToWindow|{id}")) {
                states[at].title = Some(title);
            }
        }
        let mut changed = BTreeMap::new();
        for (at, (id, state)) in self.ids.iter().zip(&states).enumerate() {
            if self.states.get(at) == Some(state) {
                continue;
            }
            // Every bookmark has the same enabled state (commands::states_in).
            // Send it once, including when the folders haven't been opened.
            #[cfg(target_os = "macos")]
            if id.starts_with("openBookmark|") {
                if !changed.contains_key("openBookmark") {
                    changed.insert("openBookmark".to_owned(), state.clone());
                }
                continue;
            }
            changed.insert(id.clone(), state.clone());
        }
        if !changed.is_empty() {
            match &target {
                #[cfg(target_os = "macos")]
                BarTarget::Application(_) => update_menu_bar(&changed),
                #[cfg(any(target_os = "windows", target_os = "linux"))]
                BarTarget::Window(native) => native.update(&changed),
            }
            self.states = states;
        }
    }
}

// Keep the full command index and any custom shortcuts. Only the two
// bookmark roots are deferred, after resolving keys and collecting ids.
#[cfg(target_os = "macos")]
fn defer_folders(items: &mut [MenuItem]) -> Vec<String> {
    fn inspect(item: &MenuItem, headers: &mut Vec<String>) -> bool {
        if let Some(id) = &item.id
            && id.starts_with("header|")
            && !headers.contains(id)
        {
            headers.push(id.clone());
        }
        let mut has_key = !item.key.is_empty();
        if let Some(children) = &item.children {
            for child in children {
                has_key |= inspect(child, headers);
            }
        }
        has_key
    }
    let mut headers = Vec::new();
    for item in items {
        if !inspect(item, &mut headers)
            && let Some(children) = item.children.as_ref()
        {
            item.deferred =
                Some(serde_json::to_string(children).expect("menu descriptions serialize"));
            item.children = None;
        }
    }
    headers
}

/// Every command id the bar holds, sorted, for crate::commands::states.
fn command_ids(items: &[MenuItem]) -> Vec<String> {
    let mut ids = Vec::new();
    collect(items, &mut ids);
    ids.sort();
    ids.dedup();
    ids
}

fn collect(items: &[MenuItem], out: &mut Vec<String>) {
    for item in items {
        if let Some(id) = &item.id {
            out.push(id.clone());
        }
        if let Some(children) = &item.children {
            collect(children, out);
        }
    }
}

const EXTRA_ACTIONS: &[(&str, &str)] = &[
    ("siteControls", "Site Controls"),
    ("copyScreenshot", "Copy Screenshot"),
    ("toggleDeveloperMode", "Toggle Developer Mode"),
    ("tidyTabs", "Group Tabs"),
    ("undoPinnedFolderMove", "Undo Sidebar Change"),
    ("showOnboarding", "Set Up Bay"),
    ("clearCookiesAndCache", "Clear Cookies and Cache"),
    ("alwaysOpenSiteIn|chromium", "Always Open Site in Chromium"),
    ("alwaysOpenSiteIn|webkit", "Always Open Site in WebKit"),
];

fn bar(d: &Dynamic) -> Vec<MenuItem> {
    let mut items = main_bar(d);
    if let Some(children) = items.first_mut().and_then(|item| item.children.as_mut()) {
        children.extend(
            EXTRA_ACTIONS
                .iter()
                .map(|(id, title)| cmd(title, id).hidden()),
        );
    }
    items
}

const MOVE_TO_WINDOW: &str = "Move to Window";
const ADD_TO_FOLDER: &str = "Add Bookmark to Folder";

fn main_bar(d: &Dynamic) -> Vec<MenuItem> {
    let app = "Bay";
    let select_tab: Vec<MenuItem> = (1..=8)
        .map(|i| {
            key(
                cmd_arg(&format!("Tab {i}"), "selectTab", &i.to_string()),
                &i.to_string(),
                CMD,
            )
            .hidden()
        })
        .collect();
    let mut tabs = vec![
        key(
            cmd(bay_runtime::desktop_text::label("pageMenu.back"), "back"),
            "[",
            CMD,
        ),
        key(
            cmd(
                bay_runtime::desktop_text::label("pageMenu.forward"),
                "forward",
            ),
            "]",
            CMD,
        ),
        key(
            cmd(bay_runtime::desktop_text::label("pageMenu.back"), "back"),
            LEFT_ARROW,
            CMD,
        )
        .hidden(),
        key(
            cmd(
                bay_runtime::desktop_text::label("pageMenu.forward"),
                "forward",
            ),
            RIGHT_ARROW,
            CMD,
        )
        .hidden(),
        MenuItem::separator(),
        key(cmd("Back Through Tabs", "tabBack"), "[", CMD_OPT),
        key(cmd("Forward Through Tabs", "tabForward"), "]", CMD_OPT),
        MenuItem::separator(),
        key(cmd("Next Tab", "nextTab"), "]", CMD_SHIFT),
        key(cmd("Previous Tab", "previousTab"), "[", CMD_SHIFT),
        key(cmd("Next Tab", "nextTab"), "}", CMD).hidden(),
        key(cmd("Previous Tab", "previousTab"), "{", CMD).hidden(),
        key(cmd("Next Tab", "nextTab"), PAGE_DOWN, CTRL).hidden(),
        key(cmd("Previous Tab", "previousTab"), PAGE_UP, CTRL).hidden(),
        key(cmd("Next Tab", "nextTab"), DOWN_ARROW, CMD_OPT).hidden(),
        key(cmd("Previous Tab", "previousTab"), UP_ARROW, CMD_OPT).hidden(),
        key(cmd("Move Tab Down", "moveTabDown"), PAGE_DOWN, CTRL_SHIFT).hidden(),
        key(cmd("Move Tab Up", "moveTabUp"), PAGE_UP, CTRL_SHIFT).hidden(),
        key(cmd("Search Tabs…", "searchTabs"), "a", CMD_SHIFT),
        key(
            cmd_arg("Tab Switcher (Forward)", "tabSwitcher", "forward"),
            "\t",
            CTRL,
        )
        .hidden(),
        key(
            cmd_arg("Tab Switcher (Backward)", "tabSwitcher", "backward"),
            "\t",
            CTRL_SHIFT,
        )
        .hidden(),
        key(cmd("Back to Pinned URL", "returnToPinnedUrl"), "\r", CMD).hidden(),
    ];
    tabs.extend(select_tab);
    tabs.extend([
        key(cmd("Last Tab", "selectLastTab"), "9", CMD).hidden(),
        MenuItem::separator(),
        key(cmd("Pin Tab", "togglePinRow"), "d", CMD_SHIFT),
        cmd("Add to Favorites", "togglePin"),
        cmd("Keep Tab", "keepTab"),
        cmd("Duplicate", "duplicateTab"),
        key(cmd("New Group with Tab", "newGroupWithTabs"), "n", CMD_CTRL),
        key(cmd("New Group with Tab", "newGroupWithTabs"), "p", CMD_CTRL).hidden(),
        key(cmd("New Tab in Group", "newTabInGroup"), "c", CMD_CTRL).hidden(),
        key(cmd("Close Group", "closeTabGroup"), "w", CMD_CTRL).hidden(),
        MenuItem::separator(),
        MenuItem::submenu("Move to Space", move_to_space(d)),
        MenuItem::submenu(MOVE_TO_WINDOW, move_to_window(d)),
        key(
            cmd_arg("Move to New Window", "moveTabToWindow", "new"),
            "n",
            CMD_OPT_SHIFT,
        ),
        MenuItem::separator(),
        key(cmd("Bookmark This Page", "bookmarkPage"), "d", CMD),
        MenuItem::submenu(ADD_TO_FOLDER, bookmark_to_folder(d)),
        MenuItem::separator(),
        key(cmd("Rename…", "renameTab"), "r", CMD_CTRL),
        cmd("Change Icon…", "changeTabIcon"),
        cmd("Mute Site", "toggleMute"),
        MenuItem::separator(),
        cmd("Reopen in WebKit", "reopenInEngine"),
        key(cmd("Ask About This Page…", "askPage"), "a", CMD_OPT),
    ]);

    let mut window = vec![
        key(std("Minimize", "performMiniaturize:"), "m", CMD),
        key(std("Minimize All", "miniaturizeAll:"), "m", CMD_OPT).alternate(),
        std("Zoom", "performZoom:"),
        std("Arrange in Front", "arrangeInFront:"),
        cmd("Keep Window on Top", "toggleKeepOnTop"),
        MenuItem::separator(),
        key(cmd("Downloads", "downloads"), "j", CMD_SHIFT),
        key(cmd("Downloads", "downloads"), "l", CMD_OPT).hidden(),
        key(cmd("Downloads", "downloads"), "l", CMD_SHIFT).hidden(),
        key(cmd("Downloads", "downloads"), "l", OPT_SHIFT).hidden(),
        cmd("Task Manager", "taskManager"),
        cmd("Merge All Windows", "mergeAllWindows"),
    ];
    if d.spaces.len() >= 2 {
        window.push(MenuItem::separator());
        window.push(MenuItem::submenu("Spaces", spaces(d)));
    }
    window.push(key(cmd("Spaces", "openSpaceMenu"), "m", CMD_SHIFT).hidden());

    vec![
        MenuItem::submenu(
            app,
            vec![
                std(&format!("About {app}"), "orderFrontStandardAboutPanel:"),
                MenuItem::separator(),
                key(
                    cmd(
                        &format!("{}…", bay_runtime::desktop_text::label("settings.title")),
                        "openSettings",
                    ),
                    ",",
                    CMD,
                ),
                cmd("Import from Another Browser…", "importBrowserData"),
                MenuItem::separator(),
                MenuItem::submenu("Services", Vec::new()),
                MenuItem::separator(),
                key(std(&format!("Hide {app}"), "hide:"), "h", CMD),
                key(std("Hide Others", "hideOtherApplications:"), "h", CMD_OPT),
                std("Show All", "unhideAllApplications:"),
                MenuItem::separator(),
                key(
                    cmd(
                        &bay_runtime::desktop_text::label("desktop.quitApp").replace("{app}", app),
                        "quit",
                    ),
                    "q",
                    CMD,
                ),
            ],
        ),
        MenuItem::submenu(
            "File",
            vec![
                key(
                    cmd(bay_runtime::desktop_text::label("bar.newTab"), "newTab"),
                    "t",
                    CMD,
                ),
                key(cmd("New Tab in Group", "newTabInGroup"), "t", CMD_OPT),
                key(cmd("New Window", "newWindow"), "n", CMD),
                key(
                    cmd("New Incognito Window", "newIncognitoWindow"),
                    "n",
                    CMD_SHIFT,
                ),
                key(cmd("New Little Bay Window", "newLittleBay"), "n", CMD_OPT),
                cmd(
                    "Open Links from Other Apps in Main Window",
                    "toggleOpenLinksInLittleBay",
                ),
                key(cmd("Reopen Closed Tab", "reopenClosedTab"), "t", CMD_SHIFT),
                cmd("Reopen Closed Window", "reopenClosedWindow"),
                key(cmd("Open File…", "openFile"), "o", CMD),
                cmd("Edit Markdown File…", "editMarkdownFile"),
                cmd("Export Markdown to Easel", "markdownToEasel"),
                key(cmd("Join Meeting", "joinMeeting"), "j", CMD_CTRL),
                MenuItem::separator(),
                key(cmd("Open Command Bar", "focusCommandBar"), "l", CMD),
                key(cmd("Open Command Bar", "focusCommandBar"), F5, CTRL).hidden(),
                MenuItem::separator(),
                key(cmd("Close Window", "closeWindow"), "w", CMD_SHIFT),
                key(
                    cmd(bay_runtime::desktop_text::label("pin.close"), "closeTab"),
                    "w",
                    CMD,
                ),
                key(cmd("Close Other Tabs", "closeOtherTabs"), "w", CMD_OPT),
                key(cmd("Close All Tabs", "closeAllTabs"), "k", CMD_SHIFT),
                key(cmd("Archive Inactive Tabs", "cleanUpTabs"), "k", CMD_OPT),
                MenuItem::separator(),
                cmd("Save Page As…", "savePage"),
                key(cmd("New Easel", "newEasel"), "e", CTRL_SHIFT),
                cmd("Open Library", "openLibrary"),
                key(cmd("Capture", "capture"), "2", CMD_SHIFT),
                key(cmd("Capture", "capture"), "@", CMD).hidden(),
                cmd("Capture Full Page", "captureFullPage"),
                key(
                    cmd("Capture in Portrait", "capturePortrait"),
                    "",
                    &["option"],
                )
                .alternate(),
                cmd("Boost This Site", "newBoost"),
                cmd("Zap Elements", "zapElements"),
                cmd("Share…", "share"),
                key(
                    cmd("Email Page Location", "emailPageLocation"),
                    "i",
                    CMD_SHIFT,
                ),
                key(cmd("Print…", "print"), "p", CMD),
                key(
                    cmd("Print Using System Dialog…", "printWithSystemDialog"),
                    "p",
                    CMD_OPT,
                ),
            ],
        ),
        MenuItem::submenu(
            "Edit",
            vec![
                key(std("Undo", "undo:"), "z", CMD),
                key(std("Redo", "redo:"), "z", CMD_SHIFT),
                MenuItem::separator(),
                key(std("Cut", "cut:"), "x", CMD),
                key(std("Copy", "copy:"), "c", CMD),
                key(cmd("Copy URL", "copyUrl"), "c", CMD_SHIFT),
                key(
                    cmd("Copy URL as Markdown", "copyUrlAsMarkdown"),
                    "c",
                    CMD_OPT_SHIFT,
                ),
                key(std("Paste", "paste:"), "v", CMD),
                key(
                    std("Paste and Match Style", "pasteAsPlainText:"),
                    "v",
                    CMD_SHIFT,
                ),
                std("Delete", "delete:"),
                key(std("Select All", "selectAll:"), "a", CMD),
                MenuItem::separator(),
                MenuItem::submenu(
                    "Find",
                    vec![
                        key(cmd("Find…", "findInPage"), "f", CMD),
                        key(cmd("Find and Replace…", "findAndReplace"), "f", CMD_OPT),
                        key(cmd("Find Next", "findNext"), "g", CMD),
                        key(cmd("Find Previous", "findPrevious"), "g", CMD_SHIFT),
                        key(
                            cmd("Use Selection for Find", "useSelectionForFind"),
                            "e",
                            CMD,
                        ),
                        key(cmd("Jump to Selection", "jumpToSelection"), "j", CMD),
                    ],
                ),
                MenuItem::submenu(
                    "Spelling and Grammar",
                    vec![
                        key(
                            std("Show Spelling and Grammar", "showGuessPanel:"),
                            ":",
                            CMD,
                        ),
                        key(std("Check Document Now", "checkSpelling:"), ";", CMD),
                        MenuItem::separator(),
                        std(
                            "Check Spelling While Typing",
                            "toggleContinuousSpellChecking:",
                        ),
                        std("Check Grammar With Spelling", "toggleGrammarChecking:"),
                        std(
                            "Correct Spelling Automatically",
                            "toggleAutomaticSpellingCorrection:",
                        ),
                    ],
                ),
                MenuItem::submenu(
                    "Substitutions",
                    vec![
                        std("Show Substitutions", "orderFrontSubstitutionsPanel:"),
                        MenuItem::separator(),
                        std("Smart Copy/Paste", "toggleSmartInsertDelete:"),
                        std("Smart Quotes", "toggleAutomaticQuoteSubstitution:"),
                        std("Smart Dashes", "toggleAutomaticDashSubstitution:"),
                        std("Smart Links", "toggleAutomaticLinkDetection:"),
                        std("Data Detectors", "toggleAutomaticDataDetection:"),
                        std("Text Replacement", "toggleAutomaticTextReplacement:"),
                    ],
                ),
                MenuItem::submenu(
                    "Transformations",
                    vec![
                        std("Make Upper Case", "uppercaseWord:"),
                        std("Make Lower Case", "lowercaseWord:"),
                        std("Capitalize", "capitalizeWord:"),
                    ],
                ),
                MenuItem::submenu(
                    "Speech",
                    vec![
                        std("Start Speaking", "startSpeaking:"),
                        std("Stop Speaking", "stopSpeaking:"),
                    ],
                ),
                MenuItem::submenu(
                    "AutoFill",
                    vec![
                        cmd_arg("Contact…", "autofill", "contact"),
                        cmd_arg("Passwords…", "autofill", "passwords"),
                        cmd_arg("Credit Card…", "autofill", "creditCard"),
                    ],
                ),
            ],
        ),
        MenuItem::submenu(
            "View",
            vec![
                MenuItem::submenu(
                    "Appearance",
                    vec![
                        cmd_arg("Automatic", "setAppearance", "auto"),
                        cmd_arg("Light", "setAppearance", "light"),
                        cmd_arg("Dark", "setAppearance", "dark"),
                    ],
                ),
                cmd(bay_runtime::desktop_text::label("pageMenu.stop"), "stop"),
                key(
                    cmd(
                        bay_runtime::desktop_text::label("pageMenu.reload"),
                        "reload",
                    ),
                    "r",
                    CMD,
                ),
                key(cmd("Force Reload Page", "forceReload"), "r", CMD_SHIFT).alternate(),
                MenuItem::separator(),
                key(
                    cmd("Show Tabs in Sidebar", "toggleTabLayout"),
                    "s",
                    CMD_SHIFT,
                ),
                key(cmd("Auto-Hide Tabs", "toggleSidebar"), "s", CMD),
                key(cmd("Auto-Hide Tabs", "toggleSidebar"), "f", CMD_SHIFT).hidden(),
                key(cmd("Focus Sidebar", "focusSidebar"), ".", CMD),
                MenuItem::separator(),
                key(cmd("Split View Actions…", "splitActions"), "y", CTRL_SHIFT),
                key(cmd("Open Split Pane", "openSplitPane"), "=", CTRL_SHIFT),
                key(
                    cmd("Focus Next Split Pane", "focusNextPane"),
                    "]",
                    CTRL_SHIFT,
                ),
                key(
                    cmd("Focus Previous Split Pane", "focusPreviousPane"),
                    "[",
                    CTRL_SHIFT,
                ),
                key(
                    cmd("Remove Pane from Split", "removeFromSplit"),
                    "-",
                    CTRL_SHIFT,
                ),
                key(cmd("Open Split Pane", "openSplitPane"), "+", CTRL).hidden(),
                key(cmd("Remove Pane from Split", "removeFromSplit"), "_", CTRL).hidden(),
                key(cmd("Focus Next Split Pane", "focusNextPane"), "}", CTRL).hidden(),
                key(
                    cmd("Focus Previous Split Pane", "focusPreviousPane"),
                    "{",
                    CTRL,
                )
                .hidden(),
                MenuItem::separator(),
                MenuItem::submenu(
                    "Show Bookmarks Bar",
                    vec![
                        cmd_arg("Always", "setBookmarksBar", "always"),
                        cmd_arg("On New Tab Only", "setBookmarksBar", "newTab"),
                        cmd_arg("Never", "setBookmarksBar", "never"),
                        MenuItem::separator(),
                        key(
                            cmd("Toggle Bookmarks Bar", "toggleBookmarksBar"),
                            "b",
                            CMD_SHIFT,
                        ),
                    ],
                ),
                MenuItem::separator(),
                cmd("Show Full URL", "toggleFullUrl"),
                cmd("Show Address Bar in Sidebar", "toggleAddressBar"),
                cmd("Show Sidebar on Right", "toggleSidebarPosition"),
                cmd("Adaptive Dark Mode", "toggleAdaptiveDarkMode"),
                cmd(
                    "Adaptive Dark Mode for This Site",
                    "toggleAdaptiveDarkModeForSite",
                ),
                cmd("Cast…", "cast"),
                MenuItem::separator(),
                key(cmd("Actual Size", "zoomReset"), "0", CMD),
                key(cmd("Zoom In", "zoomIn"), "+", CMD),
                key(cmd("Zoom In", "zoomIn"), "=", CMD).hidden(),
                key(cmd("Zoom Out", "zoomOut"), "-", CMD),
                MenuItem::separator(),
                key(
                    std("Enter Full Screen", "toggleFullScreen:"),
                    "f",
                    &["function"],
                ),
                key(std("Enter Full Screen", "toggleFullScreen:"), "f", CMD_CTRL).hidden(),
                MenuItem::separator(),
                MenuItem::submenu(
                    "Developer",
                    vec![
                        key(cmd("View Source", "viewSource"), "u", CMD_OPT),
                        key(cmd("Developer Tools", "devTools"), "i", CMD_OPT),
                        key(cmd("Inspect Elements", "inspectElements"), "c", CMD_OPT),
                        key(cmd("JavaScript Console", "javaScriptConsole"), "j", CMD_OPT),
                        key(cmd("Developer Tools", "toggleDevTools"), F12, &[]).hidden(),
                        key(cmd("Caret Browsing", "caretBrowsing"), F7, &[]).hidden(),
                    ],
                ),
            ],
        ),
        MenuItem::submenu(
            bay_runtime::desktop_text::label("settings.group.tabs"),
            tabs,
        ),
        MenuItem::submenu(
            bay_runtime::desktop_text::label("settings.bookmarks"),
            bookmarks_menu(d),
        ),
        MenuItem::submenu(
            bay_runtime::desktop_text::label("history.title"),
            history_menu(d),
        ),
        MenuItem::submenu("Extensions", extensions_menu(d)),
        MenuItem::submenu("Window", window).role("windows"),
        MenuItem::submenu(
            "Help",
            vec![
                key(cmd("Report a Problem…", "sendFeedback"), "i", CMD_OPT_SHIFT),
                cmd("Keyboard Shortcuts", "keyboardShortcuts"),
                cmd("Tool Tour", "toolTour"),
                MenuItem::separator(),
                cmd("Copy Diagnostics", "copyDiagnostics"),
                cmd("Copy Last Freeze", "copyLastFreeze"),
                cmd("Record Performance Issue…", "recordPerformanceIssue"),
            ],
        )
        .role("help"),
    ]
}

/// The window's extensions, then Add, Manage and Pin (Menus.swift buildExtensions).
fn extensions_menu(d: &Dynamic) -> Vec<MenuItem> {
    let mut items: Vec<MenuItem> = d
        .extensions
        .iter()
        .map(|(id, name, icon)| MenuItem {
            image: icon.starts_with("data:").then(|| icon.clone()),
            ..cmd_arg(name, "openExtension", id)
        })
        .collect();
    if !items.is_empty() {
        items.push(MenuItem::separator());
    }
    items.extend([
        cmd("Add Extension…", "addExtension"),
        cmd("Manage Extensions…", "manageExtensions"),
        cmd("Pin Extensions…", "pinExtensions"),
    ]);
    items
}

fn spaces(d: &Dynamic) -> Vec<MenuItem> {
    let mut items: Vec<MenuItem> = d
        .spaces
        .iter()
        .enumerate()
        .map(|(i, (id, name, current))| {
            let item = cmd_arg(name, "switchSpace", id).checked(*current);
            if i < 9 {
                key(item, &(i + 1).to_string(), CTRL)
            } else {
                item
            }
        })
        .collect();
    items.extend([
        MenuItem::separator(),
        key(cmd("Next Space", "nextSpace"), RIGHT_ARROW, CMD_OPT),
        key(cmd("Previous Space", "previousSpace"), LEFT_ARROW, CMD_OPT),
        MenuItem::separator(),
        cmd("All Spaces…", "showSpaceOverview"),
        cmd("New Space…", "newSpace"),
    ]);
    items
}

fn move_to_space(d: &Dynamic) -> Vec<MenuItem> {
    let mut items: Vec<MenuItem> = d
        .spaces
        .iter()
        .map(|(id, name, current)| cmd_arg(name, "moveTabToSpace", id).checked(*current))
        .collect();
    items.push(MenuItem::separator());
    items.push(cmd_arg("New Space…", "moveTabToSpace", "new"));
    items
}

fn move_to_window(d: &Dynamic) -> Vec<MenuItem> {
    let mut items: Vec<MenuItem> = d
        .windows
        .iter()
        .map(|(id, title)| cmd_arg(title, "moveTabToWindow", id))
        .collect();
    if !items.is_empty() {
        items.push(MenuItem::separator());
    }
    items.push(cmd_arg("New Window", "moveTabToWindow", "new"));
    items
}

/// A line that names what follows and does nothing ("Recently Closed").
fn header(title: &str) -> MenuItem {
    MenuItem::action(format!("header|{title}"), title).enabled(false)
}

fn empty() -> MenuItem {
    MenuItem::action("header|Empty", "Empty").enabled(false)
}

fn bookmark_items(nodes: &[bay_runtime::menu_lists::MenuBookmark]) -> Vec<MenuItem> {
    nodes
        .iter()
        .map(|n| match &n.children {
            Some(children) => folder_item(&n.title, children),
            None => cmd_arg(&n.title, "openBookmark", &n.id),
        })
        .collect()
}

fn folder_item(title: &str, children: &[bay_runtime::menu_lists::MenuBookmark]) -> MenuItem {
    let mut items = bookmark_items(children);
    if items.is_empty() {
        items.push(empty());
    }
    MenuItem::submenu(title, items).symbol("folder")
}

/// Bookmarks (Menus.swift buildBookmarks): its commands, the newest bookmarks, and both roots' trees.
fn bookmarks_menu(d: &Dynamic) -> Vec<MenuItem> {
    let mut items = vec![
        key(cmd("Bookmark This Page", "bookmarkPage"), "d", CMD),
        cmd("Bookmark All Tabs…", "bookmarkAllTabs"),
        key(cmd("Manage Bookmarks", "manageBookmarks"), "b", CMD_OPT),
        MenuItem::separator(),
    ];
    if !d.bookmarks.recent.is_empty() {
        items.push(header("Recent Bookmarks"));
        items.extend(bookmark_items(&d.bookmarks.recent));
        items.push(MenuItem::separator());
    }
    items.push(folder_item("Bookmarks Bar", &d.bookmarks.bar));
    items.push(folder_item("Other Bookmarks", &d.bookmarks.other));
    items
}

/// Tabs › Add Bookmark to Folder: the space's top folders, then a new one.
fn bookmark_to_folder(d: &Dynamic) -> Vec<MenuItem> {
    let mut items: Vec<MenuItem> = d
        .bookmarks
        .folders
        .iter()
        .map(|(id, title)| cmd_arg(title, "addBookmarkToFolder", id))
        .collect();
    if !items.is_empty() {
        items.push(MenuItem::separator());
    }
    items.push(cmd_arg("New Folder…", "addBookmarkToFolder", "new"));
    items
}

/// History (Menus.swift buildHistory): its commands, then what was closed, and the closed groups.
fn history_menu(d: &Dynamic) -> Vec<MenuItem> {
    let mut items = vec![
        key(
            cmd(
                &format!("{}…", bay_runtime::desktop_text::label("history.title")),
                "showHistory",
            ),
            "y",
            CMD,
        ),
        key(
            cmd("Clear Browsing Data…", "clearBrowsingData"),
            BACKSPACE,
            CMD_SHIFT,
        ),
        MenuItem::separator(),
        header("Recently Closed"),
    ];
    items.extend(
        d.closed
            .iter()
            .map(|(id, title)| cmd_arg(title, "restoreClosed", id)),
    );
    if d.closed.is_empty() {
        items.push(empty());
    }
    if !d.closed_groups.is_empty() {
        items.push(MenuItem::separator());
        items.push(header("Recently Closed Groups"));
        items.extend(
            d.closed_groups
                .iter()
                .map(|(id, title)| cmd_arg(title, "restoreClosed", id)),
        );
    }
    items
}

/// Inspect the final menu, including alternate keys and dynamic Space commands
/// omitted from the editable list. Existing actions always take precedence.
fn taken(items: &[MenuItem], chord: &str) -> Option<String> {
    for item in items {
        if let Some(children) = &item.children {
            if let Some(title) = taken(children, chord) {
                return Some(title);
            }
        } else if !item.key.is_empty()
            && combo_id(&Combo {
                key: item.key.clone(),
                modifiers: item.modifiers.clone(),
            }) == chord
        {
            return Some(item.title.clone());
        }
    }
    None
}

fn effective_bar(b: &Browser) -> Vec<MenuItem> {
    let dynamic = Dynamic::of(b, &mut None);
    let items = bar(&dynamic);
    #[cfg(target_os = "macos")]
    let items = with_shortcuts(items, &dynamic.shortcuts);
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    let items = native_items(
        items,
        b.settings.value("shortcuts"),
        cfg!(target_os = "linux"),
        false,
    );
    items
}

pub(crate) fn pin_key_taken(b: &Browser, combo: &Combo) -> Option<String> {
    let items = effective_bar(b);
    let chord = combo_id(combo);
    if bay_runtime::links_pane::little_bay_combo(b.settings.value("littleBayShortcut"))
        .is_some_and(|other| combo_id(&other) == chord)
    {
        return Some("Little Bay".into());
    }
    taken(&items, &chord)
}

/// Route only the installed F6 accelerators, leaving the editable command IDs and
/// alternate split shortcuts intact.
#[cfg(any(target_os = "windows", target_os = "linux", test))]
fn install_focus_cycle(items: &mut [MenuItem]) {
    for item in items {
        if let Some(children) = &mut item.children {
            install_focus_cycle(children);
        }
        if item.key != "\u{F709}" {
            continue;
        }
        match item.id.as_deref() {
            Some("focusNextPane") if item.modifiers.is_empty() => {
                item.id = Some("focusSidebar|nextRegion".into());
                item.title = "Focus Next Region".into();
            }
            Some("focusPreviousPane") if item.modifiers == ["shift"] => {
                item.id = Some("focusSidebar|previousRegion".into());
                item.title = "Focus Previous Region".into();
            }
            _ => {}
        }
    }
}

fn install_pins(items: &mut [MenuItem], bindings: &[(String, Combo)]) {
    for (id, combo) in bindings {
        if taken(items, &combo_id(combo)).is_some() {
            continue;
        }
        if let Some(children) = items.first_mut().and_then(|menu| menu.children.as_mut()) {
            let mut item = cmd("Focus Pin", id).hidden();
            item.key.clone_from(&combo.key);
            item.modifiers.clone_from(&combo.modifiers);
            children.push(item);
        }
    }
}

/// The bar's actions with their own keys, for Settings › Shortcuts (Menus.swift shortcutList).
pub fn shortcut_list(b: &Browser) -> Vec<bay_runtime::shortcuts::MenuShortcut> {
    let built = bar(&Dynamic::of(b, &mut None));
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    let built = native_items(built, None, cfg!(target_os = "linux"), false);
    let items = serde_json::to_value(built).unwrap_or_default();
    let mut shortcuts = bay_runtime::shortcuts::shortcut_list(&items);
    // Menus.swift exposes Quit as a standard AppKit action, with fixed keys.
    for item in shortcuts.iter_mut().filter(|item| item.id == "quit") {
        item.id = format!("std:{} > {}", item.path.join(" > "), item.title);
        item.remappable = false;
    }
    shortcuts
}

/// The bar with the person's keys on its commands (Menus.swift applyShortcuts).
#[cfg(target_os = "macos")]
fn with_shortcuts(
    mut items: Vec<MenuItem>,
    overrides: &bay_runtime::shortcuts::Overrides,
) -> Vec<MenuItem> {
    fn visible(items: &[MenuItem], out: &mut std::collections::HashSet<String>) {
        for item in items {
            if let Some(children) = item.children.as_ref() {
                visible(children, out);
            } else if !item.hidden
                && let Some(id) = item.id.as_ref()
            {
                out.insert(id.clone());
            }
        }
    }
    fn apply(
        items: &mut [MenuItem],
        overrides: &bay_runtime::shortcuts::Overrides,
        visible: &std::collections::HashSet<String>,
    ) {
        for item in items {
            if let Some(children) = item.children.as_mut() {
                apply(children, overrides, visible);
            } else if let Some(id) = item.id.as_deref()
                && item.selector.is_none()
            {
                let own = bay_runtime::shortcuts::Combo {
                    key: item.key.clone(),
                    modifiers: item.modifiers.clone(),
                };
                let keys = bay_runtime::shortcuts::bar_keys(
                    id,
                    item.hidden && visible.contains(id),
                    &own,
                    overrides,
                );
                item.key = keys.key;
                item.modifiers = keys.modifiers;
            }
        }
    }
    if !overrides.is_empty() {
        let mut shown = std::collections::HashSet::new();
        visible(&items, &mut shown);
        apply(&mut items, overrides, &shown);
    }
    items
}

/// Windows/Linux keys (keyBindings.ts): a command's from Settings and @bay/platform's desktop table, an editing
/// action's fixed key (FIXED_SHORTCUTS there), and none for the Mac's other keys, which would steal the
/// desktop's (⌘H, ⌘M). Each key goes to the first shown item that runs it, and no key goes to two items.
/// A saved chord with both Command and Control keeps both; the host reports it as a shortcut it can't take.
#[cfg(any(target_os = "windows", target_os = "linux", test))]
fn native_items(
    mut items: Vec<MenuItem>,
    setting: Option<&serde_json::Value>,
    linux: bool,
    small: bool,
) -> Vec<MenuItem> {
    use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};

    const MACOS_ONLY_SELECTORS: &[&str] = &[
        "orderFrontStandardAboutPanel:",
        "hide:",
        "hideOtherApplications:",
        "unhideAllApplications:",
        "arrangeInFront:",
        "showGuessPanel:",
        "checkSpelling:",
        "toggleContinuousSpellChecking:",
        "toggleGrammarChecking:",
        "toggleAutomaticSpellingCorrection:",
        "orderFrontSubstitutionsPanel:",
        "toggleSmartInsertDelete:",
        "toggleAutomaticQuoteSubstitution:",
        "toggleAutomaticDashSubstitution:",
        "toggleAutomaticLinkDetection:",
        "toggleAutomaticDataDetection:",
        "toggleAutomaticTextReplacement:",
        "uppercaseWord:",
        "lowercaseWord:",
        "capitalizeWord:",
        "startSpeaking:",
        "stopSpeaking:",
    ];

    const LITTLE_BAY_TOP_MENUS: &[&str] = &["Bay", "File", "Edit", "View", "Window", "Help"];

    const LITTLE_BAY_COMMANDS: &[&str] = &[
        "openSettings",
        "quit",
        "newWindow",
        "newIncognitoWindow",
        "newLittleBay",
        "openFile",
        "focusCommandBar",
        "closeWindow",
        "closeTab",
        "savePage",
        "print",
        "printWithSystemDialog",
        "copyUrl",
        "copyUrlAsMarkdown",
        "findInPage",
        "findAndReplace",
        "findNext",
        "findPrevious",
        "useSelectionForFind",
        "jumpToSelection",
        "setAppearance",
        "stop",
        "reload",
        "forceReload",
        "zoomReset",
        "zoomIn",
        "zoomOut",
        "viewSource",
        "devTools",
        "inspectElements",
        "javaScriptConsole",
        "toggleDevTools",
        "caretBrowsing",
        "toggleKeepOnTop",
        "sendFeedback",
        "keyboardShortcuts",
        "copyDiagnostics",
    ];

    fn keep_command(id: &str, small: bool) -> bool {
        let cmd = id.split('|').next().unwrap_or(id);
        if !crate::platform::capabilities::Capabilities::CHROMIUM_DESKTOP.allows_command(cmd) {
            return false;
        }
        if !small {
            return true;
        }
        LITTLE_BAY_COMMANDS.contains(&cmd)
    }

    fn prune(items: Vec<MenuItem>, small: bool, top_level: bool) -> Vec<MenuItem> {
        let mut out: Vec<MenuItem> = Vec::new();
        for mut item in items {
            if item.separator {
                if !out.is_empty() && !out.last().is_some_and(|prev| prev.separator) {
                    out.push(item);
                }
                continue;
            }
            if top_level && small && !LITTLE_BAY_TOP_MENUS.contains(&item.title.as_str()) {
                continue;
            }
            if let Some(children) = item.children.take() {
                if item.title == "Services" && children.is_empty() {
                    continue;
                }
                let pruned = prune(children, small, false);
                if pruned.iter().all(|c| c.separator || c.hidden) {
                    continue;
                }
                item.children = Some(pruned);
                out.push(item);
                continue;
            }
            if let Some(selector) = item.selector.as_deref() {
                if MACOS_ONLY_SELECTORS.contains(&selector) {
                    continue;
                }
                out.push(item);
                continue;
            }
            if let Some(id) = item.id.as_deref()
                && !keep_command(id, small)
            {
                continue;
            }
            out.push(item);
        }
        while out.last().is_some_and(|item| item.separator) {
            out.pop();
        }
        out
    }

    items = prune(items, small, true);

    /// What a leaf runs: its standard action, else its command.
    fn name(item: &MenuItem) -> Option<&String> {
        item.selector.as_ref().or(item.id.as_ref())
    }
    fn scan(items: &[MenuItem], commands: &mut BTreeSet<String>, shown: &mut HashSet<String>) {
        for item in items {
            if let Some(children) = &item.children {
                scan(children, commands, shown);
            } else if let Some(name) = name(item) {
                if item.selector.is_none() {
                    commands.insert(name.clone());
                }
                if !item.hidden {
                    shown.insert(name.clone());
                }
            }
        }
    }
    /// The shown items take their command's first key; then, with `extra`, the hidden copies of a shown item take
    /// its other keys (Ctrl+PageDown shows on Next Tab, Arc's Ctrl+Alt+Down works too).
    fn apply(
        items: &mut [MenuItem],
        keys: &mut HashMap<String, VecDeque<Combo>>,
        shown: &HashSet<String>,
        extra: bool,
    ) {
        for item in items {
            if let Some(children) = item.children.as_mut() {
                apply(children, keys, shown, extra);
                continue;
            }
            let Some(name) = name(item).cloned() else {
                continue;
            };
            let copy = item.hidden && shown.contains(&name);
            if !extra {
                item.key.clear();
                item.modifiers.clear();
            }
            if copy != extra {
                continue;
            }
            if let Some(combo) = keys.get_mut(&name).and_then(VecDeque::pop_front) {
                item.key = combo.key;
                item.modifiers = combo.modifiers;
            }
        }
    }

    let mut commands = BTreeSet::new();
    let mut shown = HashSet::new();
    scan(&items, &mut commands, &mut shown);
    let bindings = bay_runtime::desktop_shortcuts::effective(setting, &commands);
    let taken: HashSet<String> = bindings.iter().map(|b| combo_id(&b.combo)).collect();
    let mut keys: HashMap<String, VecDeque<Combo>> = HashMap::new();
    for b in bindings.into_iter().filter(|b| !b.id.is_empty()) {
        keys.entry(b.id).or_default().push_back(b.combo);
    }
    // The table names spaces by place ("switchSpace|#2" is Alt+2); the Space menu's items, in order, by id.
    fn space_items(items: &[MenuItem], out: &mut Vec<String>) {
        for item in items {
            match (&item.children, &item.id) {
                (Some(children), _) => space_items(children, out),
                (None, Some(id)) if id.starts_with("switchSpace|") && !out.contains(id) => {
                    out.push(id.clone());
                }
                _ => {}
            }
        }
    }
    let mut space_ids = Vec::new();
    space_items(&items, &mut space_ids);
    for (n, id) in space_ids.into_iter().enumerate() {
        if let Some(combos) = keys.remove(&format!("switchSpace|#{}", n + 1)) {
            keys.entry(id).or_default().extend(combos);
        }
    }
    let control = &["control"][..];
    let fixed = [
        ("undo:", "z", control),
        ("redo:", "z", &["control", "shift"][..]),
        ("cut:", "x", control),
        ("copy:", "c", control),
        ("paste:", "v", control),
        ("selectAll:", "a", control),
        ("toggleFullScreen:", "\u{F70E}", &[][..]),
    ];
    let quit = linux.then_some(("quit", "q", control));
    for (name, key, modifiers) in fixed.into_iter().chain(quit) {
        let combo = Combo::new(key, modifiers);
        if !taken.contains(&combo_id(&combo)) {
            keys.entry(name.to_owned())
                .or_insert_with(|| [combo].into());
        }
    }
    apply(&mut items, &mut keys, &shown, false);
    apply(&mut items, &mut keys, &shown, true);
    items
}

/// Resolve the Space switcher's hints from the menu accelerators the host installs.
pub(crate) fn space_hint_keys(b: &Browser, modifiers: gpui::Modifiers) -> BTreeMap<String, String> {
    fn collect(items: &[MenuItem], held: &[&str], result: &mut BTreeMap<String, String>) {
        for item in items {
            if let Some(children) = &item.children {
                collect(children, held, result);
            }
            let Some(id) = item
                .id
                .as_deref()
                .and_then(|id| id.strip_prefix("switchSpace|"))
            else {
                continue;
            };
            if item.modifiers.len() != held.len()
                || !item
                    .modifiers
                    .iter()
                    .all(|key| held.contains(&key.as_str()))
                || item.key.chars().count() != 1
                || !item.key.chars().all(|c| c.is_ascii_alphanumeric())
            {
                continue;
            }
            result.insert(id.to_owned(), item.key.to_uppercase());
        }
    }
    let held = [
        (modifiers.control, "control"),
        (modifiers.platform, "command"),
        (modifiers.shift, "shift"),
        (modifiers.alt, "option"),
        (modifiers.function, "function"),
    ]
    .into_iter()
    .filter_map(|(on, name)| on.then_some(name))
    .collect::<Vec<_>>();
    let mut result = BTreeMap::new();
    if held.is_empty() {
        return result;
    }
    let items = effective_bar(b);
    collect(&items, &held, &mut result);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn leaves<'a>(items: &'a [MenuItem], out: &mut Vec<&'a MenuItem>) {
        for item in items {
            match &item.children {
                Some(children) => leaves(children, out),
                None => out.push(item),
            }
        }
    }

    #[test]
    fn pin_shortcut_install_respects_hidden_menu_alternates() {
        let mut menu = bar(&Dynamic::default());
        install_pins(
            &mut menu,
            &[
                ("focusPin|taken".into(), Combo::new(PAGE_DOWN, CTRL)),
                ("focusPin|free".into(), Combo::new("8", CMD_OPT_SHIFT)),
            ],
        );
        let ids = command_ids(&menu);
        assert!(!ids.contains(&"focusPin|taken".to_owned()));
        assert!(ids.contains(&"focusPin|free".to_owned()));
    }

    #[test]
    fn menu_shape_ignores_selection_but_tracks_space_names_and_order() {
        let mut a = Dynamic::default();
        a.spaces.push(("one".into(), "Home".into(), true));
        a.spaces.push(("two".into(), "Work".into(), false));
        let mut b = a.clone();
        b.spaces[0].2 = false;
        b.spaces[1].2 = true;
        assert_eq!(a, b);
        b.spaces.swap(0, 1);
        assert_ne!(a, b);
        b.spaces.swap(0, 1);
        b.spaces[0].1 = "Personal".into();
        assert_ne!(a, b);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn space_checkmarks_move_in_both_menus() {
        let mut b = Browser::new(bay_state::store::resolve_typed, bay_runtime::clock::now_ms);
        let window = b.create_window(Default::default());
        let home = b.windows[&window].space_id.clone();
        let work = b.create_space("Work", None, None, None, None);
        let facts = commands::AppFacts {
            markdown: &|_| false,
            back_to_new_tab: &|_| false,
            on_top: &|_| false,
            app_dark: false,
        };
        let ids = ["switchSpace", "moveTabToSpace"]
            .into_iter()
            .flat_map(|command| [format!("{command}|{home}"), format!("{command}|{work}")])
            .collect::<Vec<_>>();
        let checks = |b: &Browser| {
            commands::states(b, &facts, &ids)
                .iter()
                .map(|state| state.checked)
                .collect::<Vec<_>>()
        };
        assert_eq!(checks(&b), [Some(true), Some(false)].repeat(2));
        b.switch_space(&window, &work);
        assert_eq!(checks(&b), [Some(false), Some(true)].repeat(2));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn links_in_main_window_is_checked_when_they_open_there() {
        let mut b = Browser::new(bay_state::store::resolve_typed, bay_runtime::clock::now_ms);
        b.create_window(Default::default());
        let facts = commands::AppFacts {
            markdown: &|_| false,
            back_to_new_tab: &|_| false,
            on_top: &|_| false,
            app_dark: false,
        };
        let ids = ["toggleOpenLinksInLittleBay".to_owned()];
        let checked = |b: &Browser| commands::states(b, &facts, &ids)[0].checked;
        assert_eq!(checked(&b), Some(false), "Little Bay takes them at first");
        bay_runtime::little_bay::toggle_default(&mut b);
        assert_eq!(checked(&b), Some(true));
        bay_runtime::little_bay::toggle_default(&mut b);
        assert_eq!(checked(&b), Some(false));

        // A space chosen in Settings, which the older switch didn't change.
        let space = b.space_order[0].clone();
        let chosen = serde_json::json!({ "kind": "space", "spaceId": space });
        b.update_settings([("externalLinkDefault".to_owned(), chosen)]);
        assert_eq!(checked(&b), Some(true));
        bay_runtime::little_bay::toggle_default(&mut b);
        assert_eq!(checked(&b), Some(false));
    }

    #[test]
    fn desktop_commands_keep_every_key_the_table_gives_them() {
        let mut b = Browser::new(bay_state::store::resolve_typed, bay_runtime::clock::now_ms);
        b.create_window(Default::default());
        let work = b.create_space("Work", None, None, None, None);
        let mut items = native_items(bar(&Dynamic::of(&b, &mut None)), None, false, false);
        install_focus_cycle(&mut items);
        let mut all = Vec::new();
        leaves(&items, &mut all);
        let keys = |id: &str| -> Vec<(bool, String, Vec<String>)> {
            all.iter()
                .filter(|i| i.id.as_deref() == Some(id) && !i.key.is_empty())
                .map(|i| (i.hidden, i.key.clone(), i.modifiers.clone()))
                .collect()
        };
        assert_eq!(
            keys("focusSidebar|nextRegion"),
            [(false, "\u{F709}".into(), vec![])]
        );
        assert_eq!(
            keys("focusSidebar|previousRegion"),
            [(false, "\u{F709}".into(), vec!["shift".into()])]
        );
        assert!(keys("focusNextPane").iter().any(|(_, key, _)| key == "]"));
        let next = keys("nextTab");
        assert_eq!(next[0], (false, "\u{F72D}".into(), vec!["control".into()]));
        assert!(next.contains(&(
            true,
            "\u{F701}".into(),
            vec!["control".into(), "option".into()]
        )));
        assert_eq!(
            keys("toggleSidebar"),
            [(false, "s".into(), vec!["control".into()])]
        );
        assert_eq!(
            keys(&format!("switchSpace|{work}")),
            [(false, "2".into(), vec!["option".into()])]
        );
    }
}
