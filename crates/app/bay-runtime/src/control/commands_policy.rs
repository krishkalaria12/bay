//! Explicit safety policy for `commands.list` and `commands.run` (`bay commands` / `bay run`).
//!
//! Only explicitly allowlisted commands from `bay-app/src/commands.rs` may be invoked via the
//! control socket. Commands that quit Bay, open incognito windows, swap engines, alter control
//! privileges, or require native OS modal pickers are refused with a clear reason.

use super::{is_public_tab, resolve_public_window};
use bay_state::{
    Browser,
    store::{MAX_SPLIT_PANES, PaneRefused, SplitSide},
};

use serde_json::{Value, json};

use super::protocol::ControlError;

/// Policy metadata for one callable app command.
#[derive(Clone, Copy, Debug)]
pub struct CommandSpec {
    pub name: &'static str,
    pub description: &'static str,
    pub accepts_arg: bool,
    pub mutates: bool,
}

macro_rules! commands {
    ($($name:literal $([$($flag:ident),+])? => $desc:literal;)*) => {
        /// Safe commands allowed via `commands.run` / `bay run`.
        pub const SAFE_COMMANDS: &[CommandSpec] = &[$(
            CommandSpec {
                name: $name,
                description: $desc,
                accepts_arg: commands!(@arg $($($flag),+)?),
                mutates: commands!(@mut $($($flag),+)?),
            },
        )*];
    };
    (@arg) => { false };
    (@arg arg $(, $rest:ident)*) => { true };
    (@arg $other:ident $(, $rest:ident)*) => { commands!(@arg $($rest),*) };
    (@mut) => { true };
    (@mut read $(, $rest:ident)*) => { false };
    (@mut $other:ident $(, $rest:ident)*) => { commands!(@mut $($rest),*) };
}

commands! {
    "newTab" => "Open a new tab in the target window.";
    "newWindow" => "Open a new main browser window.";
    "newLittleBay" => "Open a new Little Bay window.";
    "reopenClosedTab" => "Reopen the most recently closed tab.";
    "reopenClosedWindow" => "Reopen the most recently closed window.";
    "restoreClosed" [arg] => "Restore a specific closed tab/window/group by ID.";
    "closeTab" => "Close the active tab.";
    "closeWindow" => "Close the target window.";
    "stop" => "Stop loading the active page.";
    "reload" => "Reload the active page.";
    "forceReload" => "Reload the active page ignoring cache.";
    "back" => "Navigate backward in the active tab.";
    "forward" => "Navigate forward in the active tab.";
    "nextTab" => "Activate the next tab.";
    "previousTab" => "Activate the previous tab.";
    "selectTab" [arg] => "Activate a tab by 1-based index.";
    "selectLastTab" => "Activate the last tab in the space.";
    "moveTabDown" => "Move the active tab down by one position.";
    "moveTabUp" => "Move the active tab up by one position.";
    "togglePin" => "Pin or unpin the active tab as a Favorite tile.";
    "togglePinRow" => "Pin or unpin the active tab as a pinned row.";
    "duplicateTab" => "Duplicate the active tab.";
    "toggleSidebar" => "Show or hide the sidebar.";
    "toggleTabLayout" => "Switch between sidebar and top tab layout.";
    "toggleSidebarPosition" => "Flip the sidebar between left and right.";
    "toggleAddressBar" => "Toggle address bar placement.";
    "toggleFullUrl" => "Toggle showing full URLs in the address bar.";
    "toggleAdaptiveDarkMode" => "Toggle Adaptive Dark Mode globally.";
    "toggleAdaptiveDarkModeForSite" => "Toggle Adaptive Dark Mode for the active tab's site.";
    "zoomIn" => "Zoom the active page in.";
    "zoomOut" => "Zoom the active page out.";
    "zoomReset" => "Reset zoom on the active page.";
    "devTools" => "Open DevTools for the active tab.";
    "toggleDevTools" => "Toggle DevTools for the active tab.";
    "viewSource" => "Open the page source of the active tab.";
    "mergeAllWindows" => "Merge all non-private windows into the target window.";
    "switchSpace" [arg] => "Switch the target window to a space ID.";
    "nextSpace" => "Switch to the next space.";
    "previousSpace" => "Switch to the previous space.";
    "moveTabToSpace" [arg] => "Move the active tab to a target space ID.";
    "moveTabToWindow" [arg] => "Move the active tab to a target window ID.";
    "findInPage" => "Open Find in Page on the active tab.";
    "findNext" [read] => "Jump to the next Find in Page match.";
    "findPrevious" [read] => "Jump to the previous Find in Page match.";
    "copyUrl" [read] => "Copy the active tab's URL to the clipboard.";
    "copyUrlAsMarkdown" [read] => "Copy the active tab's URL as a Markdown link.";
    "caretBrowsing" => "Toggle caret browsing on the active page.";
    "inspectElements" => "Open DevTools Elements panel on the active tab.";
    "javaScriptConsole" => "Open DevTools Console panel on the active tab.";
    "openSplitPane" [arg] => "Open a split pane beside the active tab (optional side: left/right/top/bottom).";
    "focusNextPane" => "Focus the next split pane.";
    "focusPreviousPane" => "Focus the previous split pane.";
    "removeFromSplit" => "Remove the active tab from its split view.";
    "toggleMute" => "Mute or unmute the active tab.";
    "closeOtherTabs" => "Close all other unpinned tabs in the active space.";
    "closeAllTabs" => "Close all unpinned tabs in the active space.";
    "cleanUpTabs" => "Clean up inactive unpinned tabs in the active space.";
    "tidyTabs" => "Automatically group loose tabs in the active space.";
    "keepTab" => "Keep the active tab / promote a Peek overlay.";
    "newTabInGroup" => "Open a new tab inside the active tab's group.";
    "newGroupWithTabs" => "Create a new group with the selected or active tab.";
    "closeTabGroup" => "Close the active tab's group.";
    "returnToPinnedUrl" => "Return the active pinned tab to its pinned URL.";
    "toggleKeepOnTop" => "Toggle keep-on-top for a Little Bay window.";
    "setAppearance" [arg] => "Set Bay's appearance ('auto', 'light', or 'dark').";
    "setBookmarksBar" [arg] => "Set bookmarks bar mode ('never', 'newTab', or 'always').";
    "toggleBookmarksBar" => "Toggle the bookmarks bar.";
    "toggleOpenLinksInLittleBay" => "Toggle opening external links in Little Bay.";
    "undoPinnedFolderMove" => "Undo the last pinned folder move.";
    "focusSidebar" => "Focus the sidebar in the target window.";
    "focusCommandBar" => "Open and focus the command bar in the target window.";
    "searchTabs" => "Open Search Tabs in the target window.";
    "tabSwitcher" => "Open the Tab Switcher overlay.";
    "showHistory" => "Open the History internal page.";
    "manageBookmarks" => "Open the Bookmarks manager page.";
    "bookmarkPage" => "Bookmark the active tab.";
    "bookmarkAllTabs" => "Bookmark all tabs in the active space.";
    "downloads" => "Open the Downloads view.";
    "openSettings" [arg] => "Open Bay Settings (optional pane argument).";
    "keyboardShortcuts" => "Open the Keyboard Shortcuts settings pane.";
    "openLibrary" => "Open Bay Library.";
    "newEasel" => "Create and open a new Easel.";
    "manageExtensions" => "Open the Extensions settings pane.";
    "openExtension" [arg] => "Open an extension's toolbar action by ID.";
    "cast" => "Open the Cast route picker for the target window.";
    "capture" => "Start a page capture in the target window.";
    "captureFullPage" => "Capture a full-page screenshot.";
    "copyScreenshot" [read] => "Copy a screenshot of the active page to the clipboard.";
}

/// Commands explicitly refused with tailored explanations.
const BLOCKED_REASONS: &[(&str, &str)] = &[
    ("quit", "Quitting Bay is blocked over the control socket."),
    (
        "newIncognitoWindow",
        "Private windows cannot be opened or controlled over the control socket.",
    ),
    (
        "reopenInEngine",
        "Swapping page engines is blocked over the control socket.",
    ),
    (
        "alwaysOpenSiteIn",
        "Modifying per-site engine routing via commands.run is blocked; use settings.",
    ),
    (
        "toggleDeveloperMode",
        "Changing developer mode is blocked over the control socket.",
    ),
    (
        "autofill",
        "Autofill prompts cannot be triggered over the control socket.",
    ),
    (
        "openFile",
        "Interactive OS file pickers cannot be run over the control socket.",
    ),
    (
        "print",
        "Interactive print dialogs cannot be run over the control socket.",
    ),
    (
        "printWithSystemDialog",
        "Interactive print dialogs cannot be run over the control socket.",
    ),
    (
        "savePage",
        "Interactive save dialogs cannot be run over the control socket.",
    ),
    (
        "importBrowserData",
        "Interactive browser import cannot be run over the control socket.",
    ),
    (
        "clearBrowsingData",
        "Use sites.clearBrowsingData instead of the interactive dialog.",
    ),
    (
        "clearCookiesAndCache",
        "Use sites.clearData or sites.clearBrowsingData instead.",
    ),
];

/// Validates a command name against the safe allowlist.
pub fn check_command(name: &str) -> Result<&'static CommandSpec, ControlError> {
    if let Some((_, reason)) = BLOCKED_REASONS.iter().find(|(blocked, _)| *blocked == name) {
        return Err(ControlError::refused(*reason));
    }
    SAFE_COMMANDS
        .iter()
        .find(|spec| spec.name == name)
        .ok_or_else(|| {
            ControlError::bad_request(format!(
                "Command '{name}' is not in the safe CLI command list. Run `bay commands` to see available commands."
            ))
        })
}

/// Serializes the allowlist for `commands.list`.
pub fn list_commands_json(is_supported: impl Fn(&str) -> bool) -> Value {
    let items: Vec<Value> = SAFE_COMMANDS
        .iter()
        .filter(|spec| is_supported(spec.name))
        .map(|spec| {
            json!({
                "name": spec.name,
                "description": spec.description,
                "acceptsArg": spec.accepts_arg,
                "mutates": spec.mutates,
            })
        })
        .collect();
    json!({ "commands": items })
}

pub fn split_side(value: Option<&Value>) -> Result<SplitSide, ControlError> {
    match value {
        None => Ok(SplitSide::Right),
        Some(v) => match v.as_str() {
            Some("left") => Ok(SplitSide::Left),
            Some("right") => Ok(SplitSide::Right),
            Some("top") => Ok(SplitSide::Top),
            Some("bottom") => Ok(SplitSide::Bottom),
            _ => Err(ControlError::bad_request(
                "side must be 'left', 'right', 'top', or 'bottom'.",
            )),
        },
    }
}

pub fn pane_error(err: PaneRefused) -> ControlError {
    match err {
        PaneRefused::Max => ControlError::refused(format!(
            "Split view already has the maximum {MAX_SPLIT_PANES} panes."
        )),
        PaneRefused::Invalid => {
            ControlError::bad_request("Couldn't open split pane for that anchor/tab.")
        }
    }
}

pub enum Command {
    OpenSplitPane(SplitSide),
    Named(String),
}

impl CommandSpec {
    pub fn decode(&self, params: &Value) -> Result<Command, ControlError> {
        if self.name == "openSplitPane" {
            return split_side(params.get("arg")).map(Command::OpenSplitPane);
        }
        match params.get("arg") {
            None => Ok(Command::Named(self.name.to_owned())),
            Some(Value::String(arg)) if self.accepts_arg && !arg.is_empty() => {
                Ok(Command::Named(format!("{}|{arg}", self.name)))
            }
            _ => Err(ControlError::bad_request(format!(
                "Invalid argument for '{}'.",
                self.name
            ))),
        }
    }
}

struct WindowId(String);
struct TabId(String);

pub struct CommandTarget {
    window: WindowId,
    tab: Option<TabId>,
}

impl CommandTarget {
    pub fn resolve(b: &Browser, params: &Value) -> Result<Self, ControlError> {
        let id = |key: &str| {
            params
                .get(key)
                .map(|v| {
                    v.as_str()
                        .filter(|s| !s.is_empty())
                        .ok_or_else(|| ControlError::bad_request(format!("Invalid {key}.")))
                })
                .transpose()
        };
        let requested = id("windowId")?;
        let tab = id("tabId")?
            .map(|id| {
                b.tabs
                    .get(id)
                    .filter(|t| is_public_tab(b, t) && t.peek_of.is_none())
                    .ok_or_else(|| {
                        ControlError::bad_request("Expected a non-private tab outside a peek.")
                    })
            })
            .transpose()?;
        let owner = tab.and_then(|t| b.window_for(t, Some(&t.window_id)));
        let window = resolve_public_window(b, requested.or(owner.as_deref()))?;
        let w = &b.windows[&window];
        // Little Bay can reroute a command to an unrelated main window.
        if w.is_small() {
            return Err(ControlError::refused("Commands require a main window."));
        }
        if let Some(t) = tab {
            let favorite = t.pinned && b.favorite_tab_ids(&window, None).contains(&t.id);
            let conflicting_owner =
                requested.is_some() && owner.as_deref().is_some_and(|id| id != window);
            if !favorite
                && (conflicting_owner
                    || b.window_for(t, Some(&window)).as_deref() != Some(window.as_str()))
            {
                return Err(ControlError::bad_request(
                    "The window cannot show that tab.",
                ));
            }
        }
        Ok(Self {
            window: WindowId(window),
            tab: tab.map(|t| TabId(t.id.clone())),
        })
    }

    pub fn window(&self) -> &str {
        &self.window.0
    }
    pub fn tab(&self) -> Option<&str> {
        self.tab.as_ref().map(|t| t.0.as_str())
    }

    pub fn activate(&self, b: &mut Browser) -> Result<(), ControlError> {
        if !b.windows.contains_key(self.window()) {
            return Err(ControlError::refused("Command window closed."));
        }
        if let Some(id) = self.tab() {
            if !b.tabs.contains_key(id) {
                return Err(ControlError::refused("Command target closed."));
            }
            b.activate(id, Some(self.window()));
            if b.active_tab_id(self.window(), None).as_deref() != Some(id) {
                return Err(ControlError::refused(
                    "Could not activate the requested tab.",
                ));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod target_tests;
