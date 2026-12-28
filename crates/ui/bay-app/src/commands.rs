//! The app's commands, as the menu bar and shortcuts name them.
//! A command acts on the focused window and its shown tab. `RUNS` lists the ones the GPUI app has so far: the menu bar
//! keeps the others disabled.

use std::collections::HashMap;

use bay_state::Browser;
use bay_state::store::{CreateWindow, NewTab};
use bay_widgets::MenuState;
use serde_json::json;

use crate::app::Shell;
use crate::prompts::PromptOptions;

/// The commands this build runs.
const RUNS: &[&str] = &[
    "newTab",
    "newWindow",
    "newIncognitoWindow",
    "reopenClosedTab",
    "reopenClosedWindow",
    "restoreClosed",
    "focusCommandBar",
    "closeTab",
    "closeWindow",
    "stop",
    "reload",
    "forceReload",
    "back",
    "forward",
    "nextTab",
    "previousTab",
    "tabBack",
    "tabForward",
    "selectTab",
    "focusPin",
    "selectLastTab",
    "moveTabDown",
    "moveTabUp",
    "togglePin",
    "togglePinRow",
    "duplicateTab",
    "toggleSidebar",
    "toggleTabLayout",
    "toggleSidebarPosition",
    "toggleAddressBar",
    "toggleFullUrl",
    "toggleAdaptiveDarkMode",
    "toggleAdaptiveDarkModeForSite",
    "zoomIn",
    "zoomOut",
    "zoomReset",
    "devTools",
    "toggleDevTools",
    "viewSource",
    "print",
    "mergeAllWindows",
    "switchSpace",
    "nextSpace",
    "previousSpace",
    "moveTabToSpace",
    "moveTabToWindow",
    "findInPage",
    "findAndReplace",
    "findNext",
    "findPrevious",
    "useSelectionForFind",
    "jumpToSelection",
    "copyUrl",
    "copyUrlAsMarkdown",
    "emailPageLocation",
    "printWithSystemDialog",
    "savePage",
    "caretBrowsing",
    "inspectElements",
    "javaScriptConsole",
    "openSplitPane",
    "splitActions",
    "focusNextPane",
    "focusPreviousPane",
    "removeFromSplit",
    "toggleMute",
    "closeOtherTabs",
    "closeAllTabs",
    "cleanUpTabs",
    "tidyTabs",
    "askPage",
    "keepTab",
    "newTabInGroup",
    "newGroupWithTabs",
    "closeTabGroup",
    "returnToPinnedUrl",
    "toggleKeepOnTop",
    "setAppearance",
    "setBookmarksBar",
    "toggleBookmarksBar",
    "toggleOpenLinksInLittleBay",
    "newLittleBay",
    "undoPinnedFolderMove",
    "focusSidebar",
    "renameTab",
    "newSpace",
    "quit",
    "searchTabs",
    "tabSwitcher",
    "openSpaceMenu",
    "showSpaceOverview",
    "changeTabIcon",
    "openFile",
    "editMarkdownFile",
    "markdownToEasel",
    "showHistory",
    "manageBookmarks",
    "bookmarkPage",
    "downloads",
    "clearBrowsingData",
    "openSettings",
    "keyboardShortcuts",
    "openBookmark",
    "addBookmarkToFolder",
    "bookmarkAllTabs",
    "openLibrary",
    "newEasel",
    "importBrowserData",
    "showOnboarding",
    "joinMeeting",
    "capture",
    "captureFullPage",
    "capturePortrait",
    "copyScreenshot",
    "openExtension",
    "addExtension",
    "manageExtensions",
    "pinExtensions",
    "cast",
    "share",
    "clearCookiesAndCache",
    "siteControls",
    "toolTour",
    "sendFeedback",
    "changelog",
    "copyLastFreeze",
    "toggleDeveloperMode",
    "autofill",
    "reopenInEngine",
    "alwaysOpenSiteIn",
];

fn split(id: &str) -> (&str, Option<&str>) {
    match id.split_once('|') {
        Some((command, arg)) => (command, Some(arg)),
        None => (id, None),
    }
}

pub fn runs(command: &str) -> bool {
    RUNS.contains(&command)
        && crate::platform::capabilities::command(command)
        && (command != "changelog" || changelog_url().is_some())
}

/// The release notes page for this version, when the build names one (releaseNotesUrl).
fn changelog_url() -> Option<String> {
    let page = crate::platform::about::release_notes_url()
        .filter(|u| u.starts_with("http://") || u.starts_with("https://"))?;
    Some(match crate::platform::about::version() {
        Some(version) => format!("{page}#{version}"),
        None => page,
    })
}

/// The focused window, else the frontmost one (store/model.ts resolveWindowId).
/// The window a command acts in: the Little Bay in front, else the frontmost main window (resolveWindowId skips
/// Little Bays; the Mac app's menus name the key window).
fn window_of(b: &Browser) -> Option<String> {
    b.ui.focused_window_id
        .clone()
        .filter(|w| b.windows.get(w).is_some_and(|w| w.is_small()))
        .or_else(|| b.resolve_window_id(None))
}

pub fn run(shell: &mut Shell, id: &str, cx: &mut gpui::App) {
    run_in(shell, id, None, cx);
}

/// Runs in a captured owning window, as a native window's own menu bar does. A closed origin runs nothing; it never
/// resolves to the focused or front window. A Little Bay origin keeps its usual routing to the main window.
pub fn run_for_window(shell: &mut Shell, window: &str, id: &str, cx: &mut gpui::App) {
    if shell.store.windows.contains_key(window) {
        run_in(shell, id, Some(window), cx);
    }
}

pub fn run_control(
    shell: &mut Shell,
    window: &str,
    command: bay_runtime::control::commands_policy::Command,
    cx: &mut gpui::App,
) -> Result<(), bay_runtime::control::ControlError> {
    use bay_runtime::control::commands_policy::Command;
    match command {
        Command::OpenSplitPane(side) => {
            open_split(&mut shell.store, window, side)?;
            crate::diagnostics::command("openSplitPane");
        }
        Command::Named(id) => run_for_window(shell, window, &id, cx),
    }
    Ok(())
}

fn open_split(
    b: &mut Browser,
    window: &str,
    side: bay_state::store::SplitSide,
) -> Result<(), bay_runtime::control::ControlError> {
    crate::feature_metrics::split(
        b,
        "command",
        window,
        bay_state::store::OpenPane {
            side,
            ..Default::default()
        },
    )
    .map(|_| ())
    .map_err(bay_runtime::control::commands_policy::pane_error)
}

/// `owner` None is the focused-window path the Mac bar and keys use, unchanged.
fn run_in(shell: &mut Shell, id: &str, owner: Option<&str>, cx: &mut gpui::App) {
    let target = owner.map(str::to_owned).or_else(|| window_of(&shell.store));
    let (command, arg) = split(id);
    if matches!(command, "closeTab" | "closeWindow")
        && owner.is_none()
        && crate::app::markdown::close_active_editor(cx)
    {
        return;
    }
    if !crate::platform::capabilities::command(command) {
        return;
    }
    let _command = crate::diagnostics::span("command");
    if command == "focusPin" {
        // Bypass the generic command trace: a binding contains a persistent tab ID.
        if let (Some(window), Some(tab)) = (target.as_deref(), arg)
            && bay_runtime::shortcuts::pins::public_window(&shell.store, window)
        {
            let focused = bay_runtime::shortcuts::pins::focus(&mut shell.store, window, tab);
            let outcome = if focused { "focused" } else { "paused" };
            crate::telemetry::record("pin_shortcut_result", json!({"outcome": outcome}));
        }
        return;
    }
    if command == "copyLastFreeze" {
        return crate::diagnostics::copy_last(cx);
    }
    if target
        .as_deref()
        .is_none_or(|w| crate::feature_metrics::counted(&shell.store, w))
    {
        crate::diagnostics::command(command);
    }
    // The harness's trace hears which command a key or menu ran (the shortcut sweep reads it).
    crate::sidebar::dev::record(|| serde_json::json!({ "kind": "command", "id": id }));
    if command == "toolTour" {
        return crate::onboarding::start_tour(shell.store.resolve_window_id(None), cx);
    }
    if command == "quit" {
        return match owner {
            Some(_) => shell.quit_asking_in(owner, cx),
            None => shell.quit_asking(cx),
        };
    }
    // The app's own queued work, not menu items.
    if command == "reloadTab" {
        if let Some(tab) = arg {
            shell.tab_command(tab, "reload");
        }
        return;
    }
    if command == "openSettings" || command == "keyboardShortcuts" {
        let pane = if command == "keyboardShortcuts" {
            Some("shortcuts")
        } else {
            arg
        };
        shell.settings_request = Some(pane.map(str::to_owned));
        return;
    }
    if command == "manageExtensions" {
        shell.settings_request = Some(Some("extensions".to_owned()));
        return;
    }
    if command == "importBrowserData" {
        return crate::import::open(arg.map(str::to_owned), cx);
    }
    if command == "cast" {
        return shell.with_media(|media| crate::media::toggle_cast(media, owner));
    }
    if command == "toggleAdaptiveDarkModeForSite" {
        let tab = target
            .as_ref()
            .and_then(|w| shell.store.active_tab_id(w, None));
        if let Some(tab) = tab {
            crate::adaptive_dark::toggle_site(shell, &tab, cx);
        }
        return;
    }
    // Reopen in <the other engine>, and Always Open <site> in <engine> (pageEngines.ts).
    if command == "reopenInEngine" || command == "alwaysOpenSiteIn" {
        let tab = target
            .as_ref()
            .and_then(|w| shell.store.active_tab_id(w, None));
        if let Some(tab) = tab
            && let Some(switch) = shell.store.engine_switch_for(&tab)
        {
            match command {
                "reopenInEngine" => crate::page_engines::reopen_in(&tab, &switch.other),
                _ => crate::page_engines::always_open_in(&tab, arg.unwrap_or(&switch.other)),
            }
        }
        return;
    }
    if command == "autofill" {
        return match owner {
            Some(_) => crate::prompts::request_autofill_in(shell, owner, arg, cx),
            None => crate::prompts::request_autofill(shell, arg, cx),
        };
    }
    if command == "joinMeeting" {
        match owner {
            Some(w) => crate::calendar::join_now_in(&mut shell.store, Some(w.to_owned()), cx),
            None => crate::calendar::join_now(&mut shell.store, cx),
        };
        return;
    }
    if command == "newEasel" {
        if let Some(w) = shell.store.resolve_window_id(owner) {
            crate::easel::new_easel_in(&mut shell.store, &w, cx);
        }
        return;
    }
    if command == "showOnboarding" {
        return crate::onboarding::start(shell.store.resolve_window_id(None), cx);
    }
    // Clear Browsing Data…: History, with its dialog.
    if command == "clearBrowsingData" {
        if let Some(w) = shell.store.resolve_window_id(owner) {
            open_internal_page(&mut shell.store, &w, "history");
            shell.clear_data_request = Some(w);
        }
        return;
    }
    // The bookmark dialogs: ⌘D's panel (the page bookmarked first), Bookmark All Tabs…'s.
    if command == "bookmarkPage" || command == "bookmarkAllTabs" {
        let b = &mut shell.store;
        let request = if command == "bookmarkPage" {
            bay_runtime::bookmark_dialog::bookmark_tab(b, owner)
        } else {
            bay_runtime::bookmark_dialog::bookmark_all_tabs(b, owner)
        };
        if request.is_some() {
            shell.bookmark_dialog = request;
        }
        return;
    }
    let b = &mut shell.store;
    // The commands that need no window.
    match command {
        "newWindow" => {
            b.create_window(CreateWindow {
                space_id: arg.map(str::to_owned),
                ..Default::default()
            });
            return;
        }
        "newIncognitoWindow" => {
            b.create_window(CreateWindow {
                incognito: true,
                ..Default::default()
            });
            return;
        }
        "reopenClosedWindow" => {
            b.reopen_closed_window();
            return;
        }
        "newLittleBay" => {
            bay_runtime::little_bay::open_new(b);
            return;
        }
        "toggleSidebarPosition" => {
            let right = b.settings.str("sidebarPosition") == Some("right");
            return b.update_settings([(
                "sidebarPosition".to_owned(),
                json!(if right { "left" } else { "right" }),
            )]);
        }
        "toggleAddressBar" => {
            let sidebar = b.settings.str("addressBar") == Some("sidebar");
            return b.update_settings([(
                "addressBar".to_owned(),
                json!(if sidebar { "toolbar" } else { "sidebar" }),
            )]);
        }
        "setAppearance" => {
            if let Some(mode) = arg.filter(|a| ["auto", "light", "dark"].contains(a)) {
                b.update_settings([("appearance".to_owned(), json!(mode))]);
                crate::app::set_appearance(mode);
            }
            return;
        }
        "setBookmarksBar" => {
            if let Some(mode) = arg {
                bay_runtime::bookmarks_bar::set_mode(b, mode);
            }
            return;
        }
        "toggleOpenLinksInLittleBay" => return bay_runtime::little_bay::toggle_default(b),
        "toggleFullUrl" => {
            let full = b
                .settings
                .value("showFullUrl")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            return b.update_settings([("showFullUrl".to_owned(), json!(!full))]);
        }
        "toggleAdaptiveDarkMode" => {
            let key = bay_state::store::adaptive_dark::SETTING_KEY;
            let on = bay_state::store::adaptive_dark::everywhere(&b.settings);
            return b.update_settings([(key.to_owned(), json!(!on))]);
        }
        _ => {}
    }
    // A Little Bay in front answers ⌘W, ⌘L and ⌘O itself and runs its page's commands; the rest go to the main window.
    let window = match target {
        Some(w) if b.windows.get(&w).is_some_and(|w| w.is_small()) => {
            use bay_runtime::little_bay::{Routed, route_command};
            match route_command(b, command, &w) {
                Routed::Done => return,
                Routed::Here => Some(w),
                Routed::Main(main) => main,
            }
        }
        other => other,
    };
    let Some(window_id) = window else {
        match command {
            "newTab" => {
                let w = b.create_window(CreateWindow::default());
                b.open_new_tab_panel(&w, None);
            }
            "switchSpace" if b.one_window_per_space() => {
                if let Some(space) = arg {
                    b.show_space(space);
                }
            }
            "reopenClosedTab" => {
                b.reopen_closed(None);
            }
            "restoreClosed" => {
                if let Some(entry) = arg {
                    b.restore_closed(entry, None);
                }
            }
            _ => {}
        }
        return;
    };
    let tab_id = if matches!(
        command,
        "findInPage"
            | "findAndReplace"
            | "findNext"
            | "findPrevious"
            | "useSelectionForFind"
            | "jumpToSelection"
    ) {
        shell.find_target(&window_id).map(str::to_owned)
    } else {
        b.active_tab_id(&window_id, None)
    };
    let b = &mut shell.store;
    let tab = tab_id.as_ref().and_then(|id| b.tabs.get(id)).cloned();
    let page = tab.clone().filter(|t| !t.url.is_empty());
    match command {
        "newTab" => b.open_new_tab_panel(&window_id, None),
        "reopenClosedTab" => {
            // A peek closed last comes back over its tab, as Arc's.
            if !b.reopen_peek(&window_id) {
                b.reopen_closed(Some(&window_id));
            }
        }
        "restoreClosed" => {
            if let Some(entry) = arg {
                b.restore_closed(entry, Some(&window_id));
            }
        }
        // A bookmark from the Bookmarks menu, in the tab shown.
        "openBookmark" => {
            if let (Some(tab), Some(bay_state::store::BookmarkNode::Url { url, .. })) =
                (&tab, arg.and_then(|id| b.bookmarks.nodes.get(id)).cloned())
            {
                b.navigate(&tab.id, &url, true);
            }
        }
        // The page into a folder, or into a new one named in a prompt.
        "addBookmarkToFolder" => {
            if arg == Some("new") {
                let options = PromptOptions::new("New folder", "Create")
                    .placeholder("Folder name")
                    .within(&window_id);
                crate::prompts::prompt(options, cx, move |name, cx| {
                    if name.is_empty() {
                        return;
                    }
                    crate::prompts::change_store(cx, move |b| {
                        bay_runtime::bookmark_dialog::add_to_folder(
                            b,
                            Some(&window_id),
                            None,
                            Some(&name),
                        );
                    })
                });
            } else if let Some(folder) = arg {
                bay_runtime::bookmark_dialog::add_to_folder(
                    b,
                    Some(&window_id),
                    Some(folder),
                    None,
                );
            }
        }
        "focusCommandBar" => {
            let url = page.as_ref().map(|t| t.url.clone()).unwrap_or_default();
            b.open_panel(&window_id, &url);
        }
        "closeTab" => {
            if b.window_ui.get(&window_id).is_some_and(|ui| ui.panel.open) {
                b.close_panel(&window_id);
            } else if let Some(id) = shell.find_target(&window_id).map(str::to_owned)
                && shell.store.find.get(&id).is_some_and(|f| f.open)
            {
                shell.finish_find(&id);
            } else if let Some(peek) = shell.store.shown_peek(&window_id) {
                crate::peek::dismiss(&window_id, &peek.tab_id, cx);
            } else if let Some(id) = tab_id.clone() {
                shell.close_tab(&id, cx);
            }
        }
        "closeWindow" => shell.close_window(&window_id, cx),
        "stop" => shell.page_command(&window_id, "stop"),
        "reload" => shell.page_command(&window_id, "reload"),
        "forceReload" => shell.page_command(&window_id, "reloadIgnoringCache"),
        "back" | "forward" => {
            if let Some(tab) = shell.store.active_tab_id(&window_id, None) {
                shell.go(&tab, command == "back");
            }
        }
        "print" => shell.page_command(&window_id, "print"),
        "devTools" | "toggleDevTools" => shell.page_command(&window_id, "devTools"),
        "zoomIn" if page.is_some() => shell.page_zoom(&window_id, 1),
        "zoomOut" if page.is_some() => shell.page_zoom(&window_id, -1),
        "zoomReset" if page.is_some() => shell.page_zoom(&window_id, 0),
        "tabBack" | "tabForward" => {
            if b.jump_tab(&window_id, command == "tabForward") && !b.windows[&window_id].incognito {
                crate::telemetry::record("browser_action", json!({"action": "tab_jump"}));
            }
        }
        "nextTab" => b.cycle(&window_id, 1),
        "previousTab" => b.cycle(&window_id, -1),
        "selectTab" | "selectLastTab" => {
            let rows = b.numbered_tabs(&window_id);
            let at = if command == "selectLastTab" {
                rows.last()
            } else {
                arg.and_then(|n| n.parse::<usize>().ok())
                    .and_then(|n| rows.get(n.wrapping_sub(1)))
            };
            if let Some(id) = at.cloned() {
                b.activate(&id, Some(&window_id));
            }
        }
        "moveTabDown" | "moveTabUp" => {
            if let Some(t) = &tab {
                let section: Vec<String> = b
                    .visible_tab_ids(&window_id, Some(&t.space_id))
                    .into_iter()
                    .filter(|id| b.tabs.get(id).is_some_and(|o| o.pinned == t.pinned))
                    .collect();
                let at = section.iter().position(|id| *id == t.id).unwrap_or(0) as isize
                    + if command == "moveTabDown" { 1 } else { -1 };
                if at >= 0 && (at as usize) < section.len() {
                    if t.pinned {
                        let before_id = section
                            .into_iter()
                            .filter(|id| *id != t.id)
                            .nth(at as usize);
                        b.place_tabs(
                            std::slice::from_ref(&t.id),
                            bay_state::store::TabPlacement {
                                pinned: true,
                                before_id,
                                ..Default::default()
                            },
                        );
                    } else {
                        b.move_tab(&t.id, at as usize);
                    }
                }
            }
        }
        "togglePin" => {
            if let Some(t) = &tab {
                b.toggle_pin(&t.id);
            }
        }
        "togglePinRow" => {
            if let Some(t) = &tab {
                b.pin_rows(std::slice::from_ref(&t.id), !t.is_row());
            }
        }
        "duplicateTab" => {
            if let Some(t) = &tab {
                b.duplicate_tab(&t.id);
            }
        }
        "toggleSidebar" => b.toggle_sidebar(&window_id),
        "toggleTabLayout" => b.toggle_tab_layout(&window_id),
        "viewSource" => {
            if let Some(t) =
                page.filter(|t| t.url.starts_with("http") || t.url.starts_with("file:"))
            {
                b.new_tab(
                    &window_id,
                    NewTab {
                        url: Some(format!("view-source:{}", t.url)),
                        opener_id: Some(t.id.clone()),
                        space_id: Some(t.space_id.clone()),
                        ..Default::default()
                    },
                );
            }
        }
        "mergeAllWindows" => b.merge_all_windows(&window_id),
        "findInPage" | "findAndReplace" => {
            if let Some(t) = &page {
                let replace = command == "findAndReplace";
                let at = b.now() as u64;
                b.set_find(&t.id, |find| {
                    find.open = true;
                    find.replace = Some(replace);
                    find.focus_request = Some(at);
                });
            }
        }
        "findNext" | "findPrevious" => {
            if let Some(t) = &page {
                let query = b
                    .find
                    .get(&t.id)
                    .map(|f| f.query.clone())
                    .unwrap_or_default();
                if query.is_empty() {
                    let at = b.now() as u64;
                    b.set_find(&t.id, |find| {
                        find.open = true;
                        find.focus_request = Some(at);
                    });
                } else if let Some(live) = shell.live(&t.id) {
                    live.page().find(&query, command == "findNext", true);
                }
            }
        }
        "useSelectionForFind" => {
            if let (Some(t), Some(live)) = (&page, page.as_ref().and_then(|t| shell.live(&t.id))) {
                let tab = t.id.clone();
                let stamp = live.document_stamp();
                let to = shell.queue();
                live.page().evaluate("post('result', JSON.stringify(String(getSelection() || '').trim().slice(0, 500)))", move |answer| {
                    let query: String = answer.and_then(|a| serde_json::from_str(&a).ok()).unwrap_or_default();
                    if !query.is_empty() {
                        let _ = to.unbounded_send(crate::app::Inbound::FindSelection { window: window_id, tab, stamp, query });
                    }
                });
            }
        }
        "jumpToSelection" => {
            if let Some(live) = page.as_ref().and_then(|t| shell.live(&t.id)) {
                live.page().evaluate(
                    include_str!(concat!(env!("OUT_DIR"), "/jump_to_selection.js")),
                    |_| {},
                );
            }
        }
        "copyUrl" | "share" | "clearCookiesAndCache" | "siteControls" | "toggleDeveloperMode" => {
            if let Some(t) = &page {
                crate::site::command(command, &t.id, cx);
            }
        }
        "copyUrlAsMarkdown" => {
            if let Some(t) = &page {
                let title = [t.custom_title.as_deref(), Some(t.title.as_str())]
                    .into_iter()
                    .flatten()
                    .find(|s| !s.is_empty())
                    .unwrap_or(&t.url);
                let text = bay_runtime::command_bar::markdown_link(title, &t.url);
                crate::site::copy_text(&text, cx);
            }
        }
        "emailPageLocation" => {
            if let Some(t) =
                page.filter(|t| t.url.starts_with("http:") || t.url.starts_with("https:"))
            {
                let subject = [t.custom_title.as_deref(), Some(t.title.as_str())]
                    .into_iter()
                    .flatten()
                    .find(|s| !s.is_empty())
                    .unwrap_or(&t.url)
                    .to_owned();
                cx.open_url(&format!(
                    "mailto:?subject={}&body={}",
                    bay_url::encode_component(&subject),
                    bay_url::encode_component(&t.url)
                ));
            }
        }
        "printWithSystemDialog" => shell.page_run(&window_id, "systemPrint"),
        "savePage" => shell.page_run(&window_id, "savePage"),
        "caretBrowsing" => shell.page_run(&window_id, "caretBrowsing"),
        "inspectElements" => shell.page_dev_tools(&window_id, Some("inspect")),
        "javaScriptConsole" => shell.page_dev_tools(&window_id, Some("console")),
        "splitActions" => {
            if let (Some(tab), Some(origin)) = (tab_id, shell.window_handle(&window_id)) {
                crate::card::split_controls::open(origin, tab, cx);
            }
        }
        "openSplitPane" => {
            if let Ok(side) =
                bay_runtime::control::commands_policy::split_side(arg.map(|s| json!(s)).as_ref())
            {
                let _ = open_split(b, &window_id, side);
            }
        }
        "focusNextPane" => b.focus_pane(&window_id, 1),
        "focusPreviousPane" => b.focus_pane(&window_id, -1),
        "removeFromSplit" => {
            if let Some(t) = &tab {
                b.remove_tab_from_split(&t.id);
            }
        }
        "toggleMute" => {
            if let Some(t) = &page {
                b.set_site_muted(&t.id, !t.muted);
            }
        }
        "closeOtherTabs" => {
            if let Some(t) = &tab {
                let others: Vec<String> = b
                    .view_tab_ids(&window_id, None)
                    .into_iter()
                    .filter(|id| *id != t.id && b.tabs.get(id).is_some_and(|o| !o.pinned_page()))
                    .collect();
                b.close_other_tabs(&others);
            }
        }
        "closeAllTabs" => {
            let all: Vec<String> = b
                .view_tab_ids(&window_id, None)
                .into_iter()
                .filter(|id| !b.in_pinned_container(id))
                .collect();
            b.close_tabs(&all);
        }
        "cleanUpTabs" => {
            use bay_state::model::CleanupSource;
            let source = if arg == Some("clear") {
                CleanupSource::Clear
            } else {
                CleanupSource::Inactive
            };
            shell.request_archive(&window_id, source, None);
        }
        "tidyTabs" => crate::tidy::tidy_tabs(&window_id, cx),
        "askPage" => crate::ask::open(&shell.store, &window_id),
        "keepTab" => {
            if let Some(t) = tab.as_ref().filter(|t| !t.pinned_page()) {
                let kept = t.kept != Some(true);
                b.update_tab(
                    &t.id,
                    bay_state::store::TabPatch {
                        kept: Some(kept.then_some(true)),
                        ..Default::default()
                    },
                    None,
                );
            }
        }
        "newTabInGroup" => {
            let group = tab
                .as_ref()
                .and_then(|t| b.groups.values().find(|g| g.tab_ids.contains(&t.id)))
                .map(|g| g.id.clone());
            b.open_new_tab_panel(&window_id, group.as_deref());
        }
        "newGroupWithTabs" => {
            let mut ids: Vec<String> = b.selection.get(&window_id).cloned().unwrap_or_default();
            if ids.is_empty() {
                ids.extend(tab.as_ref().map(|t| t.id.clone()));
            }
            ids.retain(|id| b.tabs.get(id).is_some_and(|t| !t.pinned_page()));
            if !ids.is_empty() {
                b.create_group(&ids, None, None, None);
            }
        }
        "closeTabGroup" => {
            if let Some(group) = tab
                .as_ref()
                .and_then(|t| b.groups.values().find(|g| g.tab_ids.contains(&t.id)))
                .map(|g| g.id.clone())
            {
                b.close_group(&group);
            }
        }
        "returnToPinnedUrl" => {
            if let Some(t) = &tab {
                crate::prompts::pin_home(&t.id, &window_id, cx);
            }
        }
        "toggleKeepOnTop" => shell.toggle_keep_on_top(&window_id),
        "focusSidebar" => {
            let reverse = match arg {
                Some("previousRegion") => Some(true),
                Some("nextRegion") => Some(false),
                _ => None,
            };
            shell.focus_sidebar_request = Some((window_id.clone(), reverse));
        }
        "renameTab" => {
            if let Some(t) = &tab {
                shell.rename_request = Some((window_id.clone(), format!("t:{}", t.id)));
            }
        }
        "newSpace" => shell.edit_space = Some((window_id.clone(), String::new(), false)),
        "searchTabs" if b.window_ui.get(&window_id).is_some_and(|ui| ui.panel.open) => {
            // Keep the existing panel and its new-tab group destination intact.
            shell.expand_tab_search = Some(window_id.clone());
        }
        "searchTabs" => b.open_search_tabs(&window_id),
        "tabSwitcher" => {
            shell.switcher_request = Some((window_id.clone(), arg == Some("backward")))
        }
        "openSpaceMenu" => space_menu(shell, &window_id),
        "showSpaceOverview" => shell.overview_request = Some(window_id.clone()),
        "changeTabIcon" => {
            if let Some(t) = &tab {
                icon_menu(shell, &window_id, &t.id);
            }
        }
        "editMarkdownFile" => crate::app::markdown::edit_file(shell, &window_id, cx),
        "markdownToEasel" => shell.export_markdown(&window_id),
        "openFile" if b.shown_peek(&window_id).is_some() => {
            b.keep_peek(&window_id);
        }
        "openFile" => {
            let space = tab.as_ref().map(|t| t.space_id.clone());
            let parent = crate::platform::services::ServiceParent::capture(cx, Some(&window_id));
            let window_id = window_id.clone();
            crate::platform::answer(
                cx,
                |done| crate::platform::files::choose_files(parent, done),
                move |files, cx| {
                    crate::prompts::change_store(cx, move |b| {
                        b.opening_together(|b| {
                            for url in files {
                                b.new_tab(
                                    &window_id,
                                    NewTab {
                                        url: Some(url),
                                        space_id: space.clone(),
                                        ..Default::default()
                                    },
                                );
                            }
                        });
                    });
                },
            );
        }
        "showHistory" => open_internal_page(b, &window_id, "history"),
        "manageBookmarks" => open_internal_page(b, &window_id, "bookmarks"),
        "toggleBookmarksBar" => bay_runtime::bookmarks_bar::toggle(b, &window_id),
        "downloads" => {
            let open = b
                .window_ui
                .get(&window_id)
                .is_some_and(|ui| ui.downloads_open);
            b.set_downloads_open(&window_id, !open);
        }
        "sendFeedback" => cx.defer(|cx| bay_host::host(cx).open_feedback(cx)),
        "changelog" => {
            if let Some(url) = changelog_url() {
                b.new_tab(
                    &window_id,
                    NewTab {
                        url: Some(url),
                        ..Default::default()
                    },
                );
            }
        }
        "openLibrary" => crate::library::open_library_in(b, &window_id, arg, cx),
        "undoPinnedFolderMove" => {
            if let Some(Some((kind, data))) = b.undo_sidebar_edit(&window_id) {
                crate::live::undo(&kind, &data, cx);
            }
        }
        "switchSpace" => {
            if let Some(space) = arg {
                crate::feature_metrics::switch(b, "command", &window_id, space);
            }
        }
        "nextSpace" | "previousSpace" => {
            if let Some(space) =
                space_after(b, &window_id, if command == "nextSpace" { 1 } else { -1 })
            {
                crate::feature_metrics::switch(b, "command", &window_id, &space);
            }
        }
        "moveTabToSpace" => {
            if let (Some(t), Some(space)) = (&tab, arg) {
                crate::prompts::move_tab_to_space(&t.id, space, &window_id, cx);
            }
        }
        "capture" | "captureFullPage" | "capturePortrait" | "copyScreenshot" => {
            if let Some(t) = &page {
                crate::capture::command(shell, command, &t.id, cx);
            }
        }
        "openExtension" | "addExtension" | "pinExtensions" => {
            crate::extensions::command(&mut shell.store, &window_id, command, arg, cx)
        }
        "moveTabToWindow" => {
            if let (Some(t), Some(to)) = (&tab, arg) {
                let target = (to != "new").then_some(to);
                b.move_tabs_to_window(std::slice::from_ref(&t.id), target);
            }
        }
        _ => {}
    }
}

/// The space after (or before) the window's, round the list (lib/actions.ts cycleTarget).
fn space_after(b: &Browser, window_id: &str, delta: isize) -> Option<String> {
    let w = b.windows.get(window_id)?;
    if w.incognito || b.space_order.len() < 2 {
        return None;
    }
    let len = b.space_order.len() as isize;
    let at = b.space_order.iter().position(|id| *id == w.space_id)? as isize;
    b.space_order
        .get(((at + delta).rem_euclid(len)) as usize)
        .cloned()
}

/// Every bar command's state: the ones this build doesn't run are off, the rest follow the window and its tab.
/// What the bar's states need from the app beyond the store.
pub struct AppFacts<'a> {
    pub markdown: &'a dyn Fn(&str) -> bool,
    /// Whether a tab's page was opened from a New Tab page, so Back can show it again.
    pub back_to_new_tab: &'a dyn Fn(&str) -> bool,
    /// Whether a window floats above the others (Keep Window on Top).
    pub on_top: &'a dyn Fn(&str) -> bool,
    /// Whether the app is dark now (Adaptive Dark Mode for This Site needs it).
    pub app_dark: bool,
}

/// Each id's state, in `ids`' order.
#[cfg(target_os = "macos")]
pub fn states(b: &Browser, app: &AppFacts, ids: &[String]) -> Vec<MenuState> {
    states_in(b, app, ids, window_of(b))
}

/// State for a native bar's exact owner, including a non-focused owner.
#[cfg(any(target_os = "windows", target_os = "linux"))]
pub fn states_for_window(
    b: &Browser,
    app: &AppFacts,
    ids: &[String],
    window: &str,
) -> Vec<MenuState> {
    states_in(
        b,
        app,
        ids,
        b.windows.contains_key(window).then(|| window.to_owned()),
    )
}

fn states_in(
    b: &Browser,
    app: &AppFacts,
    ids: &[String],
    window: Option<String>,
) -> Vec<MenuState> {
    let tab = window
        .as_ref()
        .and_then(|w| b.active_tab_id(w, None))
        .and_then(|id| b.tabs.get(&id));
    let live = tab.and_then(|t| b.live.get(&t.id));
    let page = tab.is_some_and(|t| !t.url.is_empty());
    let main = window
        .as_ref()
        .and_then(|w| b.windows.get(w))
        .is_some_and(|w| !w.incognito && !w.is_small());
    let small = window
        .as_ref()
        .and_then(|w| b.windows.get(w))
        .is_some_and(|w| w.is_small());
    // Join Meeting names the meeting it joins (shellBridge.ts).
    let joining = crate::calendar::meeting_to_join(b.now());
    let switch = tab.and_then(|t| b.engine_switch_for(&t.id));
    let state_of = |id: &str| {
        let (command, _) = split(id);
        let enabled = runs(command)
            && !(small && bay_runtime::little_bay::DISABLED_COMMANDS.contains(&command))
            && match command {
                "cleanUpTabs" => window
                    .as_ref()
                    .and_then(|w| b.windows.get(w))
                    .is_some_and(|w| b.clean_up_hours(&w.space_id).is_some()),
                "markdownToEasel" => main && tab.is_some_and(|t| (app.markdown)(&t.id)),
                "editMarkdownFile" => window.is_some(),
                "splitActions" => tab.is_some() && !small,
                "focusNextPane" | "focusPreviousPane" | "removeFromSplit" => {
                    tab.is_some_and(|t| b.split_of(&t.id).is_some())
                }
                "share" => tab.is_some_and(|t| t.url.starts_with("http")),
                "back" => tab.is_some_and(|t| history_state(b, t, app.back_to_new_tab).0),
                "forward" => tab.is_some_and(|t| history_state(b, t, app.back_to_new_tab).1),
                "tabBack" | "tabForward" => window
                    .as_ref()
                    .is_some_and(|w| b.can_jump_tab(w, command == "tabForward")),
                "stop" => live.is_some_and(|l| l.is_loading),
                "reload" | "forceReload" | "zoomIn" | "zoomOut" | "zoomReset" | "print"
                | "viewSource" | "capture" | "captureFullPage" | "capturePortrait"
                | "copyScreenshot" => page,
                "closeTab" | "togglePin" | "togglePinRow" | "duplicateTab" | "moveTabDown"
                | "moveTabUp" | "moveTabToWindow" => tab.is_some(),
                "moveTabToSpace" => tab.is_some() && main,
                "focusPin" => main,
                "nextSpace" | "previousSpace" | "switchSpace" | "showSpaceOverview" => main,
                "closeWindow" | "toggleSidebar" | "nextTab" | "previousTab" | "selectTab"
                | "selectLastTab" | "mergeAllWindows" | "toggleTabLayout" | "focusCommandBar"
                | "devTools" | "toggleDevTools" => window.is_some(),
                "reopenClosedWindow" => !b.closed_windows.is_empty(),
                "bookmarkPage" | "addBookmarkToFolder" => page,
                "openBookmark" => tab.is_some(),
                "bookmarkAllTabs" => window.is_some(),
                "joinMeeting" => joining.is_some(),
                "reopenInEngine" | "alwaysOpenSiteIn" => switch.is_some(),
                "askPage" => tab.is_some_and(|t| crate::ask::can_ask(b, &t.id)),
                "toggleAdaptiveDarkModeForSite" => {
                    tab.is_some_and(|t| crate::adaptive_dark::offered(b, &t.id, app.app_dark))
                }
                _ => true,
            };
        let checked = if command == "toggleKeepOnTop" {
            window.as_deref().map(app.on_top)
        } else {
            checked(b, window.as_deref(), id)
        };
        let title = (command == "joinMeeting").then(|| match &joining {
            Some(e) => format!(
                "Join \u{201c}{}\u{201d}",
                crate::calendar::preview::title_of(e)
            ),
            None => "Join Meeting".to_owned(),
        });
        let title = title.or_else(|| {
            let w = window.as_deref().filter(|_| command == "cleanUpTabs")?;
            Some(bay_runtime::cleanup::inactive_label(b, w))
        });
        let title = title.or_else(|| {
            (command == "openFile").then(|| {
                if window.as_deref().and_then(|w| b.shown_peek(w)).is_some() {
                    "Keep as tab".to_owned()
                } else {
                    "Open File…".to_owned()
                }
            })
        });
        // Reopen in names the engine it reopens in (shellBridge.ts).
        let title = title.or_else(|| {
            let switch = switch.as_ref().filter(|_| command == "reopenInEngine")?;
            Some(crate::page_engines::reopen_title(&switch.other))
        });
        MenuState {
            enabled: Some(enabled),
            checked,
            title,
        }
    };
    // A state is the same for every item of a command (each bookmark's Open, say), but for the checkmarks that name
    // their argument.
    let mut by_command: HashMap<&str, MenuState> = HashMap::new();
    ids.iter()
        .map(|id| {
            let (command, _) = split(id);
            if matches!(
                command,
                "setAppearance" | "setBookmarksBar" | "switchSpace" | "moveTabToSpace"
            ) {
                return state_of(id);
            }
            by_command
                .entry(command)
                .or_insert_with(|| state_of(id))
                .clone()
        })
        .collect()
}

/// The bar's checkmarks (Menus.swift's state.checked): the setting each item shows.
fn checked(b: &Browser, window: Option<&str>, id: &str) -> Option<bool> {
    let (command, arg) = split(id);
    let flag = |key: &str| {
        b.settings
            .value(key)
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
    };
    let w = window.and_then(|w| b.windows.get(w));
    let tab_layout = w
        .and_then(|w| w.tab_layout.as_deref())
        .or(b.settings.str("tabLayout"))
        .unwrap_or("sidebar");
    Some(match command {
        "switchSpace" | "moveTabToSpace" => w.map(|window| window.space_id.as_str()) == Some(arg?),
        "setAppearance" => b.settings.str("appearance").unwrap_or("auto") == arg?,
        "setBookmarksBar" => b.settings.str("bookmarksBar").unwrap_or("never") == arg?,
        "toggleFullUrl" => flag("showFullUrl"),
        "toggleAdaptiveDarkMode" => flag(bay_state::store::adaptive_dark::SETTING_KEY),
        "toggleAdaptiveDarkModeForSite" => window
            .and_then(|w| b.active_tab_id(w, None))
            .is_some_and(|id| crate::adaptive_dark::chosen(b, &id)),
        "toggleAddressBar" => b.settings.str("addressBar") == Some("sidebar"),
        "toggleSidebarPosition" => b.settings.str("sidebarPosition") == Some("right"),
        "toggleTabLayout" => tab_layout == "sidebar",
        "toggleSidebar" => w.is_some_and(|w| !w.sidebar_open),
        // Its item says "in Main Window".
        "toggleOpenLinksInLittleBay" => {
            bay_runtime::little_bay::default_destination(b)
                != bay_state::store::LinkDestination::LittleBay
        }
        "keepTab" => window
            .and_then(|w| b.active_tab_id(w, None))
            .and_then(|id| b.tabs.get(&id))
            .is_some_and(|t| t.kept == Some(true)),
        "toggleMute" => window
            .and_then(|w| b.active_tab_id(w, None))
            .and_then(|id| b.tabs.get(&id))
            .is_some_and(|t| t.muted),
        _ => return None,
    })
}

/// The space before or after the window's, as ⌥⌘← and → and a mouse's side buttons go.
pub fn cycle_space(shell: &gpui::Entity<Shell>, window_id: &str, delta: isize, cx: &mut gpui::App) {
    let w = window_id.to_owned();
    crate::app::update_store(shell, cx, |b| {
        if let Some(space) = space_after(b, &w, delta) {
            crate::feature_metrics::switch(b, "menu", &w, &space);
        }
    });
}

pub use bay_runtime::pages::open_internal_page;

/// ⇧⌘M: the spaces to switch to, and New Space and Edit Theme (spaces/SpaceIndicator.tsx).
fn space_menu(shell: &mut Shell, window_id: &str) {
    use bay_widgets::MenuItem;
    let b = &shell.store;
    let current = b
        .windows
        .get(window_id)
        .map(|w| w.space_id.clone())
        .unwrap_or_default();
    let mut items: Vec<MenuItem> = b
        .space_order
        .iter()
        .filter_map(|id| b.spaces.get(id))
        .map(|s| {
            MenuItem::action(format!("space:{}", s.id), s.name.clone()).checked(s.id == current)
        })
        .collect();
    items.push(MenuItem::separator());
    items.push(MenuItem::action("overview", "All Spaces…").symbol("square.grid.2x2"));
    items.push(MenuItem::action("new", "New Space").symbol("plus"));
    items.push(
        MenuItem::action("theme", "Edit Theme…")
            .symbol("paintpalette")
            .enabled(b.spaces.contains_key(&current)),
    );
    queue_popup(shell, window_id, items, PopupAction::Space { current });
}

/// Change Icon… (sidebar/IconPicker.tsx, as a menu): an emoji or a symbol for the tab, or its page's own back.
fn icon_menu(shell: &mut Shell, window_id: &str, tab_id: &str) {
    use bay_widgets::MenuItem;
    const SYMBOLS: [&str; 16] = [
        "star",
        "heart",
        "bolt",
        "flame",
        "leaf",
        "house",
        "briefcase",
        "book",
        "envelope",
        "calendar",
        "cart",
        "music.note",
        "gamecontroller",
        "paintbrush",
        "terminal",
        "globe",
    ];
    let has_icon = shell
        .store
        .tabs
        .get(tab_id)
        .is_some_and(|t| t.custom_icon.is_some());
    let emoji: Vec<MenuItem> = bay_state::store::SPACE_EMOJI
        .iter()
        .map(|e| MenuItem::action(format!("icon:{e}"), *e))
        .collect();
    let symbols: Vec<MenuItem> = SYMBOLS
        .iter()
        .map(|s| MenuItem::action(format!("icon:symbol:{s}"), *s).symbol(s))
        .collect();
    let mut items = vec![
        MenuItem::submenu("Emoji", emoji).symbol("face.smiling"),
        MenuItem::submenu("Symbols", symbols).symbol("square.grid.2x2"),
    ];
    if has_icon {
        items.push(MenuItem::separator());
        items.push(MenuItem::action("reset", "Reset Icon").symbol("arrow.counterclockwise"));
    }
    queue_popup(
        shell,
        window_id,
        items,
        PopupAction::Icon {
            tab: tab_id.to_owned(),
            space: shell
                .store
                .tabs
                .get(tab_id)
                .map(|t| t.space_id.clone())
                .unwrap_or_default(),
        },
    );
}

enum PopupAction {
    Space {
        current: String,
    },
    /// A shared space lists a tab in windows its page isn't in, so the stale check is the tab's space.
    Icon {
        tab: String,
        space: String,
    },
}

/// An owned continuation from a command that currently borrows Shell.
pub struct PopupRequest {
    parent: crate::platform::menus::MenuParent,
    origin: gpui::AnyWindowHandle,
    window: String,
    items: Vec<bay_widgets::MenuItem>,
    action: PopupAction,
}

pub struct PopupReply {
    origin: gpui::AnyWindowHandle,
    window: String,
    action: PopupAction,
    choice: String,
}

fn queue_popup(
    shell: &Shell,
    window: &str,
    items: Vec<bay_widgets::MenuItem>,
    action: PopupAction,
) {
    let Some(parent) = shell.menu_parent(window) else {
        return;
    };
    let Some(origin) = shell.window_handle(window) else {
        return;
    };
    let _ = shell
        .queue()
        .unbounded_send(crate::app::Inbound::Popup(PopupRequest {
            parent,
            origin,
            window: window.to_owned(),
            items,
            action,
        }));
}

impl PopupRequest {
    pub(crate) fn show(self, shell: &Shell, cx: &mut gpui::App) {
        if shell.window_handle(&self.window) != Some(self.origin) {
            return;
        }
        let to = shell.queue();
        self.parent.show(self.items, cx, move |answer, _| {
            if let Ok(Some(choice)) = answer {
                let _ = to.unbounded_send(crate::app::Inbound::PopupChosen(PopupReply {
                    origin: self.origin,
                    window: self.window,
                    action: self.action,
                    choice,
                }));
            }
        });
    }
}

impl PopupReply {
    pub(crate) fn apply(self, shell: &mut Shell) {
        if shell.window_handle(&self.window) != Some(self.origin)
            || !shell.store.windows.contains_key(&self.window)
        {
            return;
        }
        match self.action {
            PopupAction::Space { current } => match self.choice.as_str() {
                "overview" => shell.overview_request = Some(self.window),
                "new" => shell.edit_space = Some((self.window, String::new(), false)),
                "theme" if shell.store.spaces.contains_key(&current) => {
                    shell.edit_space = Some((self.window, current, true));
                }
                other => {
                    if let Some(space) = other.strip_prefix("space:")
                        && shell.store.spaces.contains_key(space)
                    {
                        crate::feature_metrics::switch(
                            &mut shell.store,
                            "menu",
                            &self.window,
                            space,
                        );
                    }
                }
            },
            PopupAction::Icon { tab, space } => {
                if !shell
                    .store
                    .tabs
                    .get(&tab)
                    .is_some_and(|tab| tab.space_id == space)
                {
                    return;
                }
                let icon = match self.choice.as_str() {
                    "reset" => None,
                    value if value.starts_with("icon:") => Some(value[5..].to_owned()),
                    _ => return,
                };
                shell.store.record_sidebar_edit(Some(&self.window), |b| {
                    b.update_tab(
                        &tab,
                        bay_state::store::TabPatch {
                            custom_icon: Some(icon),
                            ..Default::default()
                        },
                        None,
                    )
                });
            }
        }
    }
}

/// Back and Forward as historyMenu.ts has them: Back past the first page opened from a New Tab page shows that New Tab
/// page again, the page kept behind it for Forward. (back, forward)
pub fn history_state(
    b: &Browser,
    tab: &bay_state::model::Tab,
    back_to_new_tab: &dyn Fn(&str) -> bool,
) -> (bool, bool) {
    let kept = tab.new_tab_history.is_some();
    let live = b.live.get(&tab.id);
    (
        !kept && (live.is_some_and(|l| l.can_go_back) || back_to_new_tab(&tab.id)),
        kept || live.is_some_and(|l| l.can_go_forward),
    )
}
