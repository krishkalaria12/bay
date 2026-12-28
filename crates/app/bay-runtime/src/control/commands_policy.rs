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

/// Safe commands allowed via `commands.run` / `bay run`.
pub const SAFE_COMMANDS: &[CommandSpec] = &[
    CommandSpec {
        name: "newTab",
        description: "Open a new tab in the target window.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "newWindow",
        description: "Open a new main browser window.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "newLittleBay",
        description: "Open a new Little Bay window.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "reopenClosedTab",
        description: "Reopen the most recently closed tab.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "reopenClosedWindow",
        description: "Reopen the most recently closed window.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "restoreClosed",
        description: "Restore a specific closed tab/window/group by ID.",
        accepts_arg: true,
        mutates: true,
    },
    CommandSpec {
        name: "closeTab",
        description: "Close the active tab.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "closeWindow",
        description: "Close the target window.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "stop",
        description: "Stop loading the active page.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "reload",
        description: "Reload the active page.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "forceReload",
        description: "Reload the active page ignoring cache.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "back",
        description: "Navigate backward in the active tab.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "forward",
        description: "Navigate forward in the active tab.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "nextTab",
        description: "Activate the next tab.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "previousTab",
        description: "Activate the previous tab.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "selectTab",
        description: "Activate a tab by 1-based index.",
        accepts_arg: true,
        mutates: true,
    },
    CommandSpec {
        name: "selectLastTab",
        description: "Activate the last tab in the space.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "moveTabDown",
        description: "Move the active tab down by one position.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "moveTabUp",
        description: "Move the active tab up by one position.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "togglePin",
        description: "Pin or unpin the active tab as a Favorite tile.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "togglePinRow",
        description: "Pin or unpin the active tab as a pinned row.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "duplicateTab",
        description: "Duplicate the active tab.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "toggleSidebar",
        description: "Show or hide the sidebar.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "toggleTabLayout",
        description: "Switch between sidebar and top tab layout.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "toggleSidebarPosition",
        description: "Flip the sidebar between left and right.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "toggleAddressBar",
        description: "Toggle address bar placement.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "toggleFullUrl",
        description: "Toggle showing full URLs in the address bar.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "toggleAdaptiveDarkMode",
        description: "Toggle Adaptive Dark Mode globally.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "toggleAdaptiveDarkModeForSite",
        description: "Toggle Adaptive Dark Mode for the active tab's site.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "zoomIn",
        description: "Zoom the active page in.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "zoomOut",
        description: "Zoom the active page out.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "zoomReset",
        description: "Reset zoom on the active page.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "devTools",
        description: "Open DevTools for the active tab.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "toggleDevTools",
        description: "Toggle DevTools for the active tab.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "viewSource",
        description: "Open the page source of the active tab.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "mergeAllWindows",
        description: "Merge all non-private windows into the target window.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "switchSpace",
        description: "Switch the target window to a space ID.",
        accepts_arg: true,
        mutates: true,
    },
    CommandSpec {
        name: "nextSpace",
        description: "Switch to the next space.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "previousSpace",
        description: "Switch to the previous space.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "moveTabToSpace",
        description: "Move the active tab to a target space ID.",
        accepts_arg: true,
        mutates: true,
    },
    CommandSpec {
        name: "moveTabToWindow",
        description: "Move the active tab to a target window ID.",
        accepts_arg: true,
        mutates: true,
    },
    CommandSpec {
        name: "findInPage",
        description: "Open Find in Page on the active tab.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "findNext",
        description: "Jump to the next Find in Page match.",
        accepts_arg: false,
        mutates: false,
    },
    CommandSpec {
        name: "findPrevious",
        description: "Jump to the previous Find in Page match.",
        accepts_arg: false,
        mutates: false,
    },
    CommandSpec {
        name: "copyUrl",
        description: "Copy the active tab's URL to the clipboard.",
        accepts_arg: false,
        mutates: false,
    },
    CommandSpec {
        name: "copyUrlAsMarkdown",
        description: "Copy the active tab's URL as a Markdown link.",
        accepts_arg: false,
        mutates: false,
    },
    CommandSpec {
        name: "caretBrowsing",
        description: "Toggle caret browsing on the active page.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "inspectElements",
        description: "Open DevTools Elements panel on the active tab.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "javaScriptConsole",
        description: "Open DevTools Console panel on the active tab.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "openSplitPane",
        description: "Open a split pane beside the active tab (optional side: left/right/top/bottom).",
        accepts_arg: true,
        mutates: true,
    },
    CommandSpec {
        name: "focusNextPane",
        description: "Focus the next split pane.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "focusPreviousPane",
        description: "Focus the previous split pane.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "removeFromSplit",
        description: "Remove the active tab from its split view.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "toggleMute",
        description: "Mute or unmute the active tab.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "closeOtherTabs",
        description: "Close all other unpinned tabs in the active space.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "closeAllTabs",
        description: "Close all unpinned tabs in the active space.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "cleanUpTabs",
        description: "Clean up inactive unpinned tabs in the active space.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "tidyTabs",
        description: "Automatically group loose tabs in the active space.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "keepTab",
        description: "Keep the active tab / promote a Peek overlay.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "newTabInGroup",
        description: "Open a new tab inside the active tab's group.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "newGroupWithTabs",
        description: "Create a new group with the selected or active tab.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "closeTabGroup",
        description: "Close the active tab's group.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "returnToPinnedUrl",
        description: "Return the active pinned tab to its pinned URL.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "toggleKeepOnTop",
        description: "Toggle keep-on-top for a Little Bay window.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "setAppearance",
        description: "Set Bay's appearance ('auto', 'light', or 'dark').",
        accepts_arg: true,
        mutates: true,
    },
    CommandSpec {
        name: "setBookmarksBar",
        description: "Set bookmarks bar mode ('never', 'newTab', or 'always').",
        accepts_arg: true,
        mutates: true,
    },
    CommandSpec {
        name: "toggleBookmarksBar",
        description: "Toggle the bookmarks bar.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "toggleOpenLinksInLittleBay",
        description: "Toggle opening external links in Little Bay.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "undoPinnedFolderMove",
        description: "Undo the last pinned folder move.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "focusSidebar",
        description: "Focus the sidebar in the target window.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "focusCommandBar",
        description: "Open and focus the command bar in the target window.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "searchTabs",
        description: "Open Search Tabs in the target window.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "tabSwitcher",
        description: "Open the Tab Switcher overlay.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "showHistory",
        description: "Open the History internal page.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "manageBookmarks",
        description: "Open the Bookmarks manager page.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "bookmarkPage",
        description: "Bookmark the active tab.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "bookmarkAllTabs",
        description: "Bookmark all tabs in the active space.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "downloads",
        description: "Open the Downloads view.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "openSettings",
        description: "Open Bay Settings (optional pane argument).",
        accepts_arg: true,
        mutates: true,
    },
    CommandSpec {
        name: "keyboardShortcuts",
        description: "Open the Keyboard Shortcuts settings pane.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "openLibrary",
        description: "Open Bay Library.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "newEasel",
        description: "Create and open a new Easel.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "manageExtensions",
        description: "Open the Extensions settings pane.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "openExtension",
        description: "Open an extension's toolbar action by ID.",
        accepts_arg: true,
        mutates: true,
    },
    CommandSpec {
        name: "cast",
        description: "Open the Cast route picker for the target window.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "capture",
        description: "Start a page capture in the target window.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "captureFullPage",
        description: "Capture a full-page screenshot.",
        accepts_arg: false,
        mutates: true,
    },
    CommandSpec {
        name: "copyScreenshot",
        description: "Copy a screenshot of the active page to the clipboard.",
        accepts_arg: false,
        mutates: false,
    },
];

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
