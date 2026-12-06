//! The menu bar, as the Mac app builds it (packages/desktop/ios/Menus.swift MainMenu.build). Every item is there; a
//! command the GPUI app doesn't run yet (crate::commands::runs) stays disabled. A command item's id is its command, or
//! `command|arg`; picking one queues it for crate::commands. Its states (enabled, checked, titles) follow the store.

use std::collections::BTreeMap;
use std::rc::Rc;

use bay_runtime::menu_lists::BookmarkMenus;
use bay_state::Browser;
use bay_state::store::Bookmarks;
use bay_widgets::{MenuItem, MenuState, set_menu_bar, update_menu_bar};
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
}

/// The bookmark menus last built, with the space and the bookmarks they were built from.
type BookmarkCache = Option<(String, Bookmarks, Rc<BookmarkMenus>)>;

impl Dynamic {
    fn of(b: &Browser, cache: &mut BookmarkCache) -> Self {
        let current =
            b.ui.focused_window_id
                .as_ref()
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
        let bookmarks = b
            .resolve_window_id(None)
            .map(|w| bookmark_menus(b, &w, cache))
            .unwrap_or_default();
        Self {
            spaces,
            windows,
            closed: bay_runtime::menu_lists::recently_closed(b),
            closed_groups: bay_runtime::menu_lists::recently_closed_groups(b),
            bookmarks,
            extensions: crate::extensions::menu_bar_items(b),
            shortcuts: bay_runtime::shortcuts::overrides_of(b.settings.value("shortcuts")),
        }
    }
}

impl PartialEq for Dynamic {
    fn eq(&self, other: &Self) -> bool {
        self.spaces == other.spaces
            && self.closed == other.closed
            && self.closed_groups == other.closed_groups
            && (Rc::ptr_eq(&self.bookmarks, &other.bookmarks) || self.bookmarks == other.bookmarks)
            && self.extensions == other.extensions
            && self.shortcuts == other.shortcuts
            && self.windows.len() == other.windows.len()
            && self
                .windows
                .iter()
                .zip(&other.windows)
                .all(|(a, b)| a.0 == b.0)
    }
}

/// The window's bookmark menus (bookmarkMenus), built again only when the bookmarks or the window's space changed.
fn bookmark_menus(b: &Browser, window_id: &str, cache: &mut BookmarkCache) -> Rc<BookmarkMenus> {
    let space = bay_runtime::bookmarks_page::bookmark_space_id(b, window_id);
    if let Some((built_for, bookmarks, menus)) = cache.as_ref()
        && *built_for == space
        && *bookmarks == b.bookmarks
    {
        return menus.clone();
    }
    let menus = Rc::new(bay_runtime::menu_lists::bookmark_menus(b, window_id));
    *cache = Some((space, b.bookmarks.clone(), menus.clone()));
    menus
}

pub struct MenuBar {
    sender: UnboundedSender<Inbound>,
    built: Option<Dynamic>,
    /// Every command id the built bar holds, sorted, for crate::commands::states.
    ids: Vec<String>,
    /// Each id's state as last sent, in `ids`' order; empty until sent.
    states: Vec<MenuState>,
    bookmarks: BookmarkCache,
}

impl MenuBar {
    pub fn new(sender: UnboundedSender<Inbound>) -> Self {
        Self {
            sender,
            built: None,
            ids: Vec::new(),
            states: Vec::new(),
            bookmarks: None,
        }
    }

    /// Where queued commands go (the app's inbound queue).
    pub fn sender(&self) -> UnboundedSender<Inbound> {
        self.sender.clone()
    }

    /// Builds the bar.
    pub fn install(&mut self, b: &Browser, app: &commands::AppFacts) {
        let dynamic = Dynamic::of(b, &mut self.bookmarks);
        self.build(dynamic, b, app);
    }

    fn build(&mut self, dynamic: Dynamic, b: &Browser, app: &commands::AppFacts) {
        let to = self.sender.clone();
        let items = bar(&dynamic);
        self.ids = command_ids(&items);
        let items = with_shortcuts(items, &dynamic.shortcuts);
        set_menu_bar(&items, move |id| {
            let _ = to.unbounded_send(Inbound::Menu(id.to_owned()));
        });
        self.built = Some(dynamic.clone());
        self.states.clear();
        self.update_states(dynamic, b, app);
    }

    /// Follows the store: the bar is built again when its spaces or windows changed, and its commands' states change
    /// in place otherwise.
    pub fn refresh(&mut self, b: &Browser, app: &commands::AppFacts) {
        let dynamic = Dynamic::of(b, &mut self.bookmarks);
        if self.built.as_ref() != Some(&dynamic) {
            return self.build(dynamic, b, app);
        }
        self.update_states(dynamic, b, app);
    }

    fn update_states(&mut self, dynamic: Dynamic, b: &Browser, app: &commands::AppFacts) {
        let mut states = commands::states(b, app, &self.ids);
        // Every window has its item in Move to Window.
        for (id, title) in dynamic.windows {
            if let Ok(at) = self.ids.binary_search(&format!("moveTabToWindow|{id}")) {
                states[at].title = Some(title);
            }
        }
        let changed: BTreeMap<String, MenuState> = self
            .ids
            .iter()
            .zip(&states)
            .enumerate()
            .filter(|(at, (_, state))| self.states.get(*at) != Some(*state))
            .map(|(_, (id, state))| (id.clone(), state.clone()))
            .collect();
        if !changed.is_empty() {
            update_menu_bar(&changed);
            self.states = states;
        }
    }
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
    ("tidyTabs", "Tidy Tabs"),
    ("undoPinnedFolderMove", "Undo Sidebar Change"),
    ("showOnboarding", "Set up Bay"),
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
        key(cmd("Go Back", "back"), "[", CMD),
        key(cmd("Go Forward", "forward"), "]", CMD),
        key(cmd("Go Back", "back"), LEFT_ARROW, CMD).hidden(),
        key(cmd("Go Forward", "forward"), RIGHT_ARROW, CMD).hidden(),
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
            cmd_arg("Tab Switcher (forward)", "tabSwitcher", "forward"),
            "\t",
            CTRL,
        )
        .hidden(),
        key(
            cmd_arg("Tab Switcher (backward)", "tabSwitcher", "backward"),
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
        cmd("Add to Essentials", "togglePin"),
        cmd("Keep Tab", "keepTab"),
        cmd("Duplicate", "duplicateTab"),
        key(cmd("New Group with Tab", "newGroupWithTabs"), "n", CMD_CTRL),
        key(cmd("New Group with Tab", "newGroupWithTabs"), "p", CMD_CTRL).hidden(),
        key(cmd("New Tab in Group", "newTabInGroup"), "c", CMD_CTRL).hidden(),
        key(cmd("Close Group", "closeTabGroup"), "w", CMD_CTRL).hidden(),
        MenuItem::separator(),
        MenuItem::submenu("Move to Space", move_to_space(d)),
        MenuItem::submenu("Move to Window", move_to_window(d)),
        key(
            cmd_arg("Move to New Window", "moveTabToWindow", "new"),
            "n",
            CMD_OPT_SHIFT,
        ),
        MenuItem::separator(),
        key(cmd("Add to Bookmarks…", "bookmarkPage"), "d", CMD),
        MenuItem::submenu("Add Bookmark to Folder", bookmark_to_folder(d)),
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
                key(cmd("Settings…", "openSettings"), ",", CMD),
                cmd("Import from Another Browser…", "importBrowserData"),
                MenuItem::separator(),
                MenuItem::submenu("Services", Vec::new()),
                MenuItem::separator(),
                key(std(&format!("Hide {app}"), "hide:"), "h", CMD),
                key(std("Hide Others", "hideOtherApplications:"), "h", CMD_OPT),
                std("Show All", "unhideAllApplications:"),
                MenuItem::separator(),
                key(cmd(&format!("Quit {app}"), "quit"), "q", CMD),
            ],
        ),
        MenuItem::submenu(
            "File",
            vec![
                key(cmd("New Tab", "newTab"), "t", CMD),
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
                key(cmd("Join Meeting", "joinMeeting"), "j", CMD_CTRL),
                MenuItem::separator(),
                key(cmd("Open Command Bar", "focusCommandBar"), "l", CMD),
                key(cmd("Open Command Bar", "focusCommandBar"), F5, CTRL).hidden(),
                MenuItem::separator(),
                key(cmd("Close Window", "closeWindow"), "w", CMD_SHIFT),
                key(cmd("Close Tab", "closeTab"), "w", CMD),
                key(cmd("Close Other Tabs", "closeOtherTabs"), "w", CMD_OPT),
                key(cmd("Close All Tabs", "closeAllTabs"), "k", CMD_SHIFT),
                key(cmd("Clean Up Tabs", "cleanUpTabs"), "k", CMD_OPT),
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
                cmd("Stop", "stop"),
                key(cmd("Refresh", "reload"), "r", CMD),
                key(cmd("Force Refresh the Page", "forceReload"), "r", CMD_SHIFT).alternate(),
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
                cmd("Cast…", "cast"),
                MenuItem::separator(),
                key(cmd("Zoom to Actual Size", "zoomReset"), "0", CMD),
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
        MenuItem::submenu("Tabs", tabs),
        MenuItem::submenu("Bookmarks", bookmarks_menu(d)),
        MenuItem::submenu("History", history_menu(d)),
        MenuItem::submenu("Extensions", extensions_menu(d)),
        MenuItem::submenu("Window", window).role("windows"),
        MenuItem::submenu(
            "Help",
            vec![
                key(cmd("Send Feedback…", "sendFeedback"), "i", CMD_OPT_SHIFT),
                cmd("Keyboard Shortcuts", "keyboardShortcuts"),
                cmd("Tool Tour", "toolTour"),
                MenuItem::separator(),
                cmd("Copy Diagnostics", "copyDiagnostics"),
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
        key(cmd("Show History…", "showHistory"), "y", CMD),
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

/// The bar's actions with their own keys, for Settings › Shortcuts (Menus.swift shortcutList).
pub fn shortcut_list(b: &Browser) -> Vec<bay_runtime::shortcuts::MenuShortcut> {
    let items = serde_json::to_value(bar(&Dynamic::of(b, &mut None))).unwrap_or_default();
    let mut shortcuts = bay_runtime::shortcuts::shortcut_list(&items);
    // Menus.swift exposes Quit as a standard AppKit action, with fixed keys.
    for item in shortcuts.iter_mut().filter(|item| item.id == "quit") {
        item.id = format!("std:{} > {}", item.path.join(" > "), item.title);
        item.remappable = false;
    }
    shortcuts
}

/// The bar with the person's keys on its commands (Menus.swift applyShortcuts).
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
