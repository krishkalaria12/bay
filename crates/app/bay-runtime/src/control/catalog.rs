//! Complete self-describing RPC method catalog across all 18 desktop control areas.

use serde_json::{Value, json};

use super::protocol::{ControlError, MethodSpec};

macro_rules! methods {
    ($(
        $(#[$meta:meta])*
        $name:literal => $area:literal, $mutates:ident, $desc:literal, $params:literal, $result:literal;
    )*) => {
        /// Full catalog of methods served over `BayControl.sock`.
        pub const ALL_METHODS: &[MethodSpec] = &[$(
            $(#[$meta])*
            MethodSpec {
                name: $name,
                area: $area,
                mutates: methods!(@mut $mutates),
                description: $desc,
                params_schema: $params,
                result_schema: $result,
            },
        )*];
    };
    (@mut read) => { false };
    (@mut write) => { true };
}

methods! {
    // 1. Control & Discovery
    "hello" => "control", read, "Negotiate protocol version and optionally announce the calling program.",
        r#"{"protocol":"integer?","caller":{"name":"string","app":"string?"}}"#, r#"{"app":"string","version":"string","protocol":"integer","minClientProtocol":"integer"}"#;
    "ping" => "control", read, "Check liveness of the running Bay control socket.",
        r#"{}"#, r#"{"ok":true}"#;
    "methods" => "control", read, "List every method the running Bay offers over the control socket, optionally filtered by name or area.",
        r#"{"name":"string?","area":"string?"}"#, r#"{"methods":[{"name":"string","area":"string","mutates":"boolean","description":"string","params":"object","result":"object"}]}"#;
    "caller" => "control", read, "Update the calling program attributed to this connection for the control pill.",
        r#"{"caller":{"name":"string","app":"string?"},"active":"boolean?"}"#, r#"{"ok":true}"#;
    "control.devtoolsEndpoint" => "control", read, "Return the live DevTools WebSocket and active-tab endpoint when terminal control is enabled.",
        r#"{}"#, r#"{"state":"string","port":"integer?","ws":"string?","active":"string?","generation":"integer?"}"#;
    "events.list" => "events", read, "List every push event type Bay emits over the native control socket.",
        r#"{}"#, r#"{"events":["string"]}"#;
    "events.subscribe" => "events", read, "Subscribe this connection to live typed Bay lifecycle events (query/fragment stripped unless fullUrls=true; private windows never emit).",
        r#"{"events":["string"],"fullUrls":"boolean?"}"#, r#"{"subscribed":true,"events":["string"],"fullUrls":"boolean"}"#;
    #[cfg(target_os = "macos")]
    "scripts.apply" => "control", write, "Ask Bay to apply the published userscripts. Requires control access.",
        r#"{}"#, r#"{"scheduled":true}"#;

    // 2. Workspace & Atomic Layout Engine
    "workspace.get" => "workspace", read, "Return the full live non-private workspace tree: windows, spaces, tabs, groups, folders, splits, peeks, and optional usage metrics.",
        r#"{"usage":"boolean?"}"#, r#"{"focusedWindowId":"string?","windows":"array","spaces":"array","tabs":"array","groups":"array","folders":"array","splits":"array","peeks":"array","usage":"object?"}"#;
    "workspace.tidy" => "workspace", write, "Group loose tabs in a window's active space using Bay's automatic site tidy plan.",
        r#"{"windowId":"string?"}"#, r#"{"grouped":"integer"}"#;
    "workspace.cleanUp" => "workspace", write, "Put away inactive unpinned tabs in a window or space.",
        r#"{"windowId":"string?","spaceId":"string?","inactiveForMs":"number?"}"#, r#"{"cleaned":"integer"}"#;
    "workspace.undoSidebar" => "workspace", write, "Undo the most recent sidebar edit in a window.",
        r#"{"windowId":"string?"}"#, r#"{"undone":"boolean"}"#;
    "apply" => "workspace", write, "Atomically validate and apply up to 500 workspace operations with $N.field references to earlier results (e.g. $0.id). Use $$ for a literal $.",
        r#"{"ops":[{"op":"string","...":"any"}],"dryRun":"boolean?"}"#, r#"{"applied":"integer","dryRun":"boolean","results":"array"}"#;

    // 3. Windows & Little Bay
    "windows.list" => "windows", read, "List all open non-private windows, including Little Bay windows.",
        r#"{}"#, r#"{"focusedWindowId":"string?","windows":"array"}"#;
    "windows.create" => "windows", write, "Open a new main window or Little Bay (small: true) window.",
        r#"{"spaceId":"string?","url":"string?","small":"boolean?","background":"boolean?","frame":"[number,number,number,number]?","size":"[number,number]?","tabIds":"string[]?"}"#, r#"{"window":"object","activeTabId":"string?"}"#;
    "windows.close" => "windows", write, "Close a non-private window.",
        r#"{"windowId":"string"}"#, r#"{"closed":true,"windowId":"string"}"#;
    "windows.focus" => "windows", write, "Focus a non-private window.",
        r#"{"windowId":"string"}"#, r#"{"focused":true,"windowId":"string"}"#;
    "windows.setFrame" => "windows", write, "Move and resize a non-private window to [x, y, width, height].",
        r#"{"windowId":"string?","frame":"[number,number,number,number]"}"#, r#"{"window":"object"}"#;
    "windows.setLayout" => "windows", write, "Set tab layout ('sidebar' or 'top') or sidebar visibility on a window.",
        r#"{"windowId":"string?","layout":"'sidebar'|'top'?","sidebarOpen":"boolean?"}"#, r#"{"window":"object"}"#;
    "windows.toggleSidebar" => "windows", write, "Toggle the sidebar open or closed in a window.",
        r#"{"windowId":"string?"}"#, r#"{"window":"object"}"#;
    "windows.switchSpace" => "windows", write, "Switch a window (main or Little Bay) to another space.",
        r#"{"windowId":"string?","spaceId":"string"}"#, r#"{"window":"object"}"#;
    "windows.mergeAll" => "windows", write, "Merge all non-private main windows into the target window.",
        r#"{"windowId":"string?"}"#, r#"{"windowId":"string","remainingWindows":"integer"}"#;

    // 4. Spaces & Profiles
    "spaces.list" => "spaces", read, "List all spaces in display order with profile isolation and theme details.",
        r#"{}"#, r#"{"defaultSpaceId":"string","spaces":"array"}"#;
    "spaces.create" => "spaces", write, "Create a new space with optional color, gradient theme, icon, or shared profile.",
        r#"{"name":"string","color":"string?","icon":"string?","shareWith":"string?","theme":{"colors":"string[]","intensity":"number?","grain":"number?"}}"#, r#"{"space":"object"}"#;
    "spaces.update" => "spaces", write, "Update a space. Omit cleanup fields to keep its policy. Set cleanUpPolicy.kind to inherit, never or afterHours (with positive hours), or use legacy cleanUpAfterHours (positive number or null for never). Supply only one form.",
        r#"{"spaceId":"string","name":"string?","color":"string?","icon":"string?","theme":"object|null?","followSite":"boolean?","cleanUpPolicy":"object?","cleanUpAfterHours":"number|null?","folded":"boolean?"}"#, r#"{"space":"object"}"#;
    "spaces.reorder" => "spaces", write, "Set the display order of spaces.",
        r#"{"spaceIds":"string[]"}"#, r#"{"spaceOrder":"string[]"}"#;
    "spaces.switch" => "spaces", write, "Switch a window to the named space.",
        r#"{"spaceId":"string","windowId":"string?"}"#, r#"{"window":"object","space":"object"}"#;
    "spaces.setDefault" => "spaces", write, "Set the default space for new windows.",
        r#"{"spaceId":"string"}"#, r#"{"defaultSpaceId":"string"}"#;
    "spaces.delete" => "spaces", write, "Ask the user to confirm deleting a space and its tabs.",
        r#"{"spaceId":"string"}"#, r#"{"deleted":"boolean","spaceId":"string"}"#;

    // 5. Tabs, Pins & Local Files
    "tabs.list" => "tabs", read, "List live non-private tabs with stable IDs, pin/group/folder/split metadata, and optional process usage.",
        r#"{"windowId":"string?","spaceId":"string?","pinned":"boolean?","usage":"boolean?"}"#, r#"{"tabs":"array","usage":"object?"}"#;
    "tabs.open" => "tabs", write, "Open a new tab in a window and/or space.",
        r#"{"url":"string?","windowId":"string?","spaceId":"string?","background":"boolean?","pinned":"boolean?","index":"integer?","openerId":"string?"}"#, r#"{"tab":"object"}"#;
    "tabs.close" => "tabs", write, "Close one tab or a list of tabs.",
        r#"{"tabId":"string?","tabIds":"string[]?"}"#, r#"{"closed":"string[]"}"#;
    "tabs.activate" => "tabs", write, "Activate a tab in its window (or a specified window), waking it if unloaded.",
        r#"{"tabId":"string","windowId":"string?"}"#, r#"{"tab":"object"}"#;
    "tabs.navigate" => "tabs", write, "Navigate a tab to a URL or search query.",
        r#"{"tabId":"string","url":"string"}"#, r#"{"tab":"object"}"#;
    "tabs.reload" => "tabs", write, "Reload a tab (optionally bypassing cache).",
        r#"{"tabId":"string","ignoreCache":"boolean?"}"#, r#"{"ok":true,"tabId":"string"}"#;
    "tabs.back" => "tabs", write, "Navigate a tab backward in history.",
        r#"{"tabId":"string"}"#, r#"{"ok":true,"tabId":"string"}"#;
    "tabs.forward" => "tabs", write, "Navigate a tab forward in history.",
        r#"{"tabId":"string"}"#, r#"{"ok":true,"tabId":"string"}"#;
    "tabs.stop" => "tabs", write, "Stop loading a tab.",
        r#"{"tabId":"string"}"#, r#"{"ok":true,"tabId":"string"}"#;
    "tabs.duplicate" => "tabs", write, "Duplicate a tab.",
        r#"{"tabId":"string"}"#, r#"{"tab":"object"}"#;
    "tabs.move" => "tabs", write, "Move a tab to a new index within its list without reloading.",
        r#"{"tabId":"string","index":"integer"}"#, r#"{"tab":"object"}"#;
    "tabs.moveToSpace" => "tabs", write, "Move a tab to another space (without reload when profiles match).",
        r#"{"tabId":"string","spaceId":"string","windowId":"string?"}"#, r#"{"tab":"object"}"#;
    "tabs.moveToWindow" => "tabs", write, "Move tabs to another window (or a new window when windowId is omitted).",
        r#"{"tabIds":"string[]","windowId":"string?"}"#, r#"{"windowId":"string","tabIds":"string[]"}"#;
    "tabs.pin" => "tabs", write, "Pin or unpin tabs as Favorites (pinned tiles).",
        r#"{"tabId":"string?","tabIds":"string[]?","pinned":"boolean"}"#, r#"{"tabIds":"string[]","pinned":"boolean"}"#;
    "tabs.pinRow" => "tabs", write, "Pin or unpin tabs as pinned rows, optionally placing them in a pinned folder.",
        r#"{"tabId":"string?","tabIds":"string[]?","pinned":"boolean","folderId":"string?"}"#, r#"{"tabIds":"string[]","pinned":"boolean","folderId":"string?"}"#;
    "tabs.returnToPinnedUrl" => "tabs", write, "Return a pinned tab to its saved pinned URL.",
        r#"{"tabId":"string"}"#, r#"{"tab":"object"}"#;
    "tabs.mute" => "tabs", write, "Mute or unmute a tab.",
        r#"{"tabId":"string","muted":"boolean"}"#, r#"{"tab":"object"}"#;
    "tabs.sleep" => "tabs", write, "Put a tab to sleep / discard its web view to free memory.",
        r#"{"tabId":"string"}"#, r#"{"tab":"object"}"#;
    "tabs.wake" => "tabs", write, "Wake an unloaded or sleeping tab.",
        r#"{"tabId":"string"}"#, r#"{"tab":"object"}"#;
    "tabs.update" => "tabs", write, "Update a tab's customTitle, customIcon, pinnedUrl, or zoom.",
        r#"{"tabId":"string","customTitle":"string|null?","customIcon":"string|null?","pinnedUrl":"string|null?","zoom":"number?"}"#, r#"{"tab":"object"}"#;
    "tabs.pinned" => "tabs", read, "Return live favorites and pinned rows across all spaces (replaces stale session.json scraping).",
        r#"{"spaceId":"string?"}"#, r#"{"pinned":"array"}"#;

    // 6. Groups & Pinned Folders & Local Files
    "groups.list" => "groups", read, "List tab groups across all non-private spaces (or one space).",
        r#"{"spaceId":"string?"}"#, r#"{"groups":"array"}"#;
    "groups.create" => "groups", write, "Create a new tab group from existing tab IDs.",
        r#"{"tabIds":"string[]","name":"string?","icon":"string?","color":"string?","pinned":"boolean?"}"#, r#"{"group":"object"}"#;
    "groups.update" => "groups", write, "Update a tab group's name, icon, color, collapsed, or pinned state.",
        r#"{"groupId":"string","name":"string?","icon":"string|null?","color":"string|null?","collapsed":"boolean?","pinned":"boolean?"}"#, r#"{"group":"object"}"#;
    "groups.addTabs" => "groups", write, "Add tabs to an existing tab group.",
        r#"{"groupId":"string","tabIds":"string[]"}"#, r#"{"group":"object"}"#;
    "groups.removeTabs" => "groups", write, "Remove tabs from their tab groups.",
        r#"{"tabIds":"string[]"}"#, r#"{"removed":"string[]"}"#;
    "groups.ungroup" => "groups", write, "Dissolve a tab group while keeping its tabs open.",
        r#"{"groupId":"string"}"#, r#"{"ungrouped":true,"groupId":"string"}"#;
    "groups.close" => "groups", write, "Close a tab group and all its tabs.",
        r#"{"groupId":"string"}"#, r#"{"closed":true,"groupId":"string"}"#;
    "groups.move" => "groups", write, "Move a tab group to a target index in its space.",
        r#"{"groupId":"string","index":"integer"}"#, r#"{"group":"object"}"#;
    "folders.list" => "groups", read, "List nested pinned folders across spaces (or one space).",
        r#"{"spaceId":"string?"}"#, r#"{"folders":"array"}"#;
    "folders.create" => "groups", write, "Create a pinned folder, optionally containing existing tabs and nested under parentId.",
        r#"{"name":"string","windowId":"string?","spaceId":"string?","parentId":"string?","beforeId":"string?","tabIds":"string[]?"}"#, r#"{"folder":"object"}"#;
    "folders.update" => "groups", write, "Rename, re-icon, or collapse/expand a pinned folder.",
        r#"{"folderId":"string","name":"string?","icon":"string|null?","collapsed":"boolean?"}"#, r#"{"folder":"object"}"#;
    "folders.move" => "groups", write, "Move a pinned folder within or across parent folders.",
        r#"{"folderId":"string","parentId":"string|null?","beforeId":"string?"}"#, r#"{"folder":"object"}"#;
    "folders.delete" => "groups", write, "Delete a pinned folder (moving its tabs out).",
        r#"{"folderId":"string"}"#, r#"{"deleted":true,"folderId":"string"}"#;
    "localFiles.list" => "groups", read, "List pinned local files and folders in a space (or all spaces).",
        r#"{"spaceId":"string?"}"#, r#"{"localFiles":"array"}"#;
    "localFiles.pin" => "groups", write, "Pin local file or folder metadata entries into a space.",
        r#"{"windowId":"string?","spaceId":"string?","files":[{"path":"string","name":"string","kind":"'file'|'folder'"}]}"#, r#"{"ids":"string[]"}"#;
    "localFiles.rename" => "groups", write, "Rename a local file pin.",
        r#"{"id":"string","name":"string"}"#, r#"{"ok":true,"id":"string"}"#;
    "localFiles.remove" => "groups", write, "Remove a local file pin.",
        r#"{"id":"string"}"#, r#"{"removed":true,"id":"string"}"#;

    // 7. Splits & Peeks
    "splits.list" => "splits", read, "List all active split views in non-private spaces.",
        r#"{"spaceId":"string?"}"#, r#"{"splits":"array"}"#;
    "splits.create" => "splits", write, "Combine 2 to 4 tabs from the same space into a split view.",
        r#"{"tabIds":"string[]","orientation":"'horizontal'|'vertical'?"}"#, r#"{"split":"object"}"#;
    "splits.openPane" => "splits", write, "Open a new or existing tab in a split pane beside the anchor tab.",
        r#"{"windowId":"string?","anchorTabId":"string?","tabId":"string?","url":"string?","side":"'left'|'right'|'top'|'bottom'?","background":"boolean?"}"#, r#"{"tabId":"string","split":"object"}"#;
    "splits.resize" => "splits", write, "Adjust split pane ratios, or those of the panes in one of its stacks (the first, or the one at stackIndex).",
        r#"{"splitId":"string","sizes":"number[]?","stackSizes":"number[]?","stackIndex":"number?"}"#, r#"{"split":"object"}"#;
    "splits.flip" => "splits", write, "Swap the pane order in a split view (or toggle orientation when toggleOrientation is true).",
        r#"{"splitId":"string","toggleOrientation":"boolean?"}"#, r#"{"split":"object"}"#;
    "splits.separate" => "splits", write, "Separate a split view (or remove one tab from its split).",
        r#"{"splitId":"string?","tabId":"string?"}"#, r#"{"separated":true}"#;
    "peeks.list" => "splits", read, "List active peek overlays in non-private windows.",
        r#"{}"#, r#"{"peeks":"array"}"#;
    "peeks.open" => "splits", write, "Open a URL in a Peek overlay from a source tab.",
        r#"{"fromTabId":"string","url":"string"}"#, r#"{"tabId":"string","fromTabId":"string"}"#;
    "peeks.close" => "splits", write, "Close the active Peek overlay in a window.",
        r#"{"windowId":"string?"}"#, r#"{"closed":true}"#;
    "peeks.keep" => "splits", write, "Promote the active Peek overlay into a regular tab.",
        r#"{"windowId":"string?"}"#, r#"{"tabId":"string?"}"#;
    "peeks.split" => "splits", write, "Open the active Peek overlay side-by-side in a split view.",
        r#"{"windowId":"string?"}"#, r#"{"split":true}"#;

    // 8. Safe App Commands
    "commands.list" => "commands", read, "List every safe Bay app command callable through commands.run / bay run.",
        r#"{}"#, r#"{"commands":[{"name":"string","description":"string","acceptsArg":"boolean","mutates":"boolean"}]}"#;
    "commands.run" => "commands", write, "Run a safe Bay app command in an optional window and/or tab without stealing OS focus.",
        r#"{"command":"string","arg":"string?","windowId":"string?","tabId":"string?"}"#, r#"{"ok":true,"command":"string","windowId":"string?"}"#;

    // 9. Bookmarks
    "bookmarks.list" => "bookmarks", read, "List or search bookmarks for a space (or default space).",
        r#"{"spaceId":"string?","query":"string?","limit":"integer?"}"#, r#"{"spaceId":"string","roots":"object","bookmarks":"array"}"#;
    "bookmarks.add" => "bookmarks", write, "Add a bookmark URL to a space's bookmarks bar or folder.",
        r#"{"spaceId":"string?","url":"string","title":"string","parentId":"string?","index":"integer?"}"#, r#"{"id":"string","spaceId":"string"}"#;
    "bookmarks.addFolder" => "bookmarks", write, "Create a bookmark folder in a space.",
        r#"{"spaceId":"string?","title":"string","parentId":"string?","index":"integer?"}"#, r#"{"id":"string","spaceId":"string"}"#;
    "bookmarks.update" => "bookmarks", write, "Update a bookmark's title and/or URL.",
        r#"{"id":"string","title":"string?","url":"string?"}"#, r#"{"ok":true,"id":"string"}"#;
    "bookmarks.move" => "bookmarks", write, "Move a bookmark or folder into another folder.",
        r#"{"id":"string","parentId":"string","index":"integer?"}"#, r#"{"ok":true,"id":"string"}"#;
    "bookmarks.remove" => "bookmarks", write, "Remove a bookmark or bookmark folder.",
        r#"{"id":"string"}"#, r#"{"removed":true,"id":"string"}"#;

    // 10. History (live via nn_history_query)
    "history.search" => "history", read, "Query live Chromium history directly via nn_history_query (sub-15ms, no SQLite file copy).",
        r#"{"query":"string?","days":"number?","limit":"integer?","domains":"boolean?","spaceId":"string?"}"#, r#"{"entries":"array","domains":"boolean"}"#;
    "history.remove" => "history", write, "Delete specific URLs from a space's browsing history.",
        r#"{"spaceId":"string?","urls":"string[]"}"#, r#"{"removed":"integer","spaceId":"string"}"#;
    "history.clear" => "history", write, "Clear browsing history for a space (optionally since a UNIX ms timestamp).",
        r#"{"spaceId":"string?","sinceMs":"number?"}"#, r#"{"cleared":true,"spaceId":"string"}"#;

    // 11. Downloads & Recently Closed
    "downloads.list" => "downloads", read, "List non-private downloads tracked by Bay.",
        r#"{"state":"string?","limit":"integer?"}"#, r#"{"downloads":"array"}"#;
    "downloads.pause" => "downloads", write, "Pause an in-progress download.",
        r#"{"id":"string"}"#, r#"{"ok":true,"id":"string"}"#;
    "downloads.resume" => "downloads", write, "Resume a paused download.",
        r#"{"id":"string"}"#, r#"{"ok":true,"id":"string"}"#;
    "downloads.cancel" => "downloads", write, "Cancel an in-progress download.",
        r#"{"id":"string"}"#, r#"{"ok":true,"id":"string"}"#;
    "downloads.clear" => "downloads", write, "Clear completed downloads from the list.",
        r#"{"windowId":"string?"}"#, r#"{"cleared":true}"#;
    "downloads.reveal" => "downloads", read, "Reveal a downloaded file in the OS file manager.",
        r#"{"id":"string"}"#, r#"{"revealed":true,"id":"string"}"#;
    "closed.list" => "downloads", read, "List recently closed tabs, windows, groups, and cleaned-up tabs.",
        r#"{"kind":"'all'|'tabs'|'windows'|'groups'|'cleaned'?"}"#, r#"{"tabs":"array","windows":"array","groups":"array","cleaned":"array"}"#;
    "closed.restore" => "downloads", write, "Restore a recently closed tab, group, window, or cleaned tab by ID (or most recent).",
        r#"{"id":"string?","kind":"'tab'|'window'|'cleaned'?","windowId":"string?"}"#, r#"{"restored":true}"#;

    // 12. Settings & Search Engines
    "settings.get" => "settings", read, "Read all Bay settings or one setting key.",
        r#"{"key":"string?"}"#, r#"{"settings":"object?","key":"string?","value":"any?","protected":"boolean?"}"#;
    "settings.schema" => "settings", read, "Return platform defaults for managed settings and the keys protected from control writes.",
        r#"{}"#, r#"{"defaults":"object","protected":"string[]"}"#;
    "settings.set" => "settings", write, "Supply key and value, a values object, or both. Unknown keys, protected keys and invalid values reject the entire patch. Use settings.schema to list managed keys.",
        r#"{"key":"string?","value":"any?","values":"object?"}"#, r#"{"updated":"string[]"}"#;
    "settings.reset" => "settings", write, "Pass only key to reset one managed setting, or {} to reset all unprotected managed settings. Protected and unfamiliar saved fields are preserved.",
        r#"{"key":"string?"}"#, r#"{"reset":"string[]"}"#;
    "search.list" => "settings", read, "List built-in and custom search engines and the active default.",
        r#"{}"#, r#"{"defaultId":"string","engines":"array"}"#;
    "search.setDefault" => "settings", write, "Set the default search engine by ID.",
        r#"{"id":"string"}"#, r#"{"defaultId":"string"}"#;
    "search.add" => "settings", write, "Add a custom search engine with name, keyword, and URL template containing %s.",
        r#"{"name":"string","keyword":"string","url":"string"}"#, r#"{"id":"string"}"#;
    "search.update" => "settings", write, "Update an existing custom search engine.",
        r#"{"id":"string","name":"string","keyword":"string","url":"string"}"#, r#"{"ok":true,"id":"string"}"#;
    "search.remove" => "settings", write, "Remove a custom search engine.",
        r#"{"id":"string"}"#, r#"{"removed":true,"id":"string"}"#;

    // 13. Site Permissions, Zoom, Clear Data & Adaptive Dark Mode
    "sites.origins" => "sites", read, "List origins with customized site settings in a space's profile.",
        r#"{"spaceId":"string?"}"#, r#"{"origins":"string[]"}"#;
    "sites.get" => "sites", read, "Read site permission overrides for an origin.",
        r#"{"origin":"string","spaceId":"string?"}"#, r#"{"origin":"string","settings":"object"}"#;
    "sites.set" => "sites", write, "Set a permission (camera, microphone, location, notifications, popups, sound, javascript, etc.) for an origin.",
        r#"{"origin":"string","type":"string","value":"'default'|'allow'|'block'|'ask'","spaceId":"string?"}"#, r#"{"ok":true,"origin":"string","type":"string","value":"string"}"#;
    "sites.reset" => "sites", write, "Reset all site permission overrides for an origin.",
        r#"{"origin":"string","spaceId":"string?"}"#, r#"{"ok":true,"origin":"string"}"#;
    "sites.zoomList" => "sites", read, "List per-host zoom levels for a space's profile.",
        r#"{"spaceId":"string?"}"#, r#"{"levels":"object"}"#;
    "sites.setZoom" => "sites", write, "Set or reset (level: 0) per-host zoom level.",
        r#"{"host":"string","level":"number","spaceId":"string?"}"#, r#"{"ok":true,"host":"string","level":"number"}"#;
    "sites.clearData" => "sites", write, "Clear cookies and storage for a single origin.",
        r#"{"origin":"string","spaceId":"string?"}"#, r#"{"cleared":true,"origin":"string","result":"object"}"#;
    "sites.clearBrowsingData" => "sites", write, "Clear selected browsing data types (cache, cookies, history, siteData, downloads) for a space.",
        r#"{"types":"string[]","sinceMs":"number?","spaceId":"string?"}"#, r#"{"cleared":true,"types":"string[]"}"#;
    "adaptiveDark.status" => "sites", read, "Read global and per-site Adaptive Dark Mode settings.",
        r#"{}"#, r#"{"enabled":"boolean","sites":"object"}"#;
    "adaptiveDark.setGlobal" => "sites", write, "Enable or disable Adaptive Dark Mode globally.",
        r#"{"enabled":"boolean"}"#, r#"{"enabled":"boolean"}"#;
    "adaptiveDark.toggleSite" => "sites", write, "Toggle Adaptive Dark Mode for a site URL or host.",
        r#"{"url":"string"}"#, r#"{"enabled":"boolean","url":"string"}"#;

    // 14. Content Blocker / Shields
    "shields.status" => "shields", read, "Read content blocker / shields enabled state, filter lists, allowed hosts, and filter counts.",
        r#"{}"#, r#"{"enabled":"boolean","lists":"array","allowedHosts":"string[]","networkFilters":"integer","cosmeticFilters":"integer"}"#;
    "shields.setEnabled" => "shields", write, "Turn the content blocker / shields on or off globally.",
        r#"{"enabled":"boolean"}"#, r#"{"enabled":"boolean"}"#;
    "shields.setList" => "shields", write, "Enable or disable a filter list by ID.",
        r#"{"id":"string","enabled":"boolean"}"#, r#"{"id":"string","enabled":"boolean"}"#;
    "shields.addList" => "shields", write, "Subscribe to a custom filter list URL.",
        r#"{"url":"string","title":"string"}"#, r#"{"id":"string?"}"#;
    "shields.removeList" => "shields", write, "Remove a custom filter list by ID.",
        r#"{"id":"string"}"#, r#"{"removed":true,"id":"string"}"#;
    "shields.setAllowed" => "shields", write, "Allow or re-shield a host.",
        r#"{"host":"string","allowed":"boolean"}"#, r#"{"host":"string","allowed":"boolean"}"#;
    "shields.userFilters" => "shields", read, "Read custom user filter rules.",
        r#"{}"#, r#"{"text":"string"}"#;
    "shields.setUserFilters" => "shields", write, "Replace custom user filter rules.",
        r#"{"text":"string"}"#, r#"{"ok":true}"#;

    // 15. Extensions
    "extensions.list" => "extensions", read, "List installed browser extensions for a space's profile.",
        r#"{"spaceId":"string?"}"#, r#"{"extensions":"array"}"#;
    "extensions.setEnabled" => "extensions", write, "Enable or disable an extension.",
        r#"{"id":"string","enabled":"boolean","spaceId":"string?"}"#, r#"{"ok":true,"id":"string","enabled":"boolean"}"#;
    "extensions.configure" => "extensions", write, "Configure extension pinned toolbar state or site access.",
        r#"{"id":"string","pinned":"boolean?","siteAccess":"'ON_ALL_SITES'|'ON_SPECIFIC_SITES'|'ON_CLICK'?","spaceId":"string?"}"#, r#"{"ok":true,"id":"string"}"#;
    "extensions.reload" => "extensions", write, "Reload an installed extension.",
        r#"{"id":"string","spaceId":"string?"}"#, r#"{"ok":true,"id":"string"}"#;
    "extensions.uninstall" => "extensions", write, "Ask the user to confirm uninstalling an extension.",
        r#"{"id":"string","spaceId":"string?"}"#, r#"{"uninstalled":"boolean","id":"string"}"#;
    "extensions.executeAction" => "extensions", write, "Trigger an extension's toolbar action in a window.",
        r#"{"id":"string","windowId":"string?"}"#, r#"{"ok":true,"id":"string"}"#;

    // 16. Media, PiP & Cast
    "media.list" => "media", read, "Inspect active media playback sessions, PiP state, and Cast routes.",
        r#"{}"#, r#"{"media":"object"}"#;
    "media.control" => "media", write, "Send a media control action (play, pause, nexttrack, previoustrack, seekforward, seekbackward, seekto) to a tab.",
        r#"{"tabId":"string","action":"string","seconds":"number?"}"#, r#"{"ok":true,"tabId":"string","action":"string"}"#;
    "media.pauseAll" => "media", write, "Pause all playing media tabs in a window.",
        r#"{"windowId":"string?"}"#, r#"{"paused":"integer"}"#;
    "media.pip" => "media", write, "Toggle, enter, or exit Picture-in-Picture for a tab.",
        r#"{"tabId":"string","mode":"'toggle'|'enter'|'exit'?"}"#, r#"{"ok":true,"tabId":"string"}"#;
    "media.cast" => "media", write, "Toggle Cast picker or stop an active Cast route.",
        r#"{"action":"'toggle'|'stop'","windowId":"string?","routeId":"string?"}"#, r#"{"ok":true}"#;

    // 17. Boosts, Easels/Library, Live Folders, Plugins & Sync
    "boosts.list" => "boosts", read, "List installed Boosts and whether Boosts are globally enabled.",
        r#"{}"#, r#"{"enabled":"boolean","boosts":"array"}"#;
    "boosts.setGlobal" => "boosts", write, "Enable or disable Boosts globally.",
        r#"{"enabled":"boolean"}"#, r#"{"enabled":"boolean"}"#;
    "boosts.setEnabled" => "boosts", write, "Enable or disable a single Boost by ID.",
        r#"{"id":"string","enabled":"boolean"}"#, r#"{"ok":true,"id":"string","enabled":"boolean"}"#;
    "boosts.delete" => "boosts", write, "Delete a Boost by ID.",
        r#"{"id":"string"}"#, r#"{"deleted":"boolean","id":"string"}"#;
    "easels.list" => "easels", read, "List all Easels and Library media metadata.",
        r#"{}"#, r#"{"easels":"array","mediaCount":"integer"}"#;
    "easels.create" => "easels", write, "Create a new Easel and optionally open it in a tab.",
        r#"{"title":"string?","open":"boolean?","windowId":"string?"}"#, r#"{"easel":"object","url":"string"}"#;
    "easels.rename" => "easels", write, "Rename an Easel.",
        r#"{"id":"string","title":"string"}"#, r#"{"ok":true,"id":"string"}"#;
    "easels.duplicate" => "easels", write, "Duplicate an Easel.",
        r#"{"id":"string"}"#, r#"{"easel":"object"}"#;
    "easels.delete" => "easels", write, "Delete an Easel by ID.",
        r#"{"id":"string"}"#, r#"{"deleted":"boolean","id":"string"}"#;
    "easels.export" => "easels", read, "Export an Easel's structured JSON document.",
        r#"{"id":"string"}"#, r#"{"easel":"object"}"#;
    "live.list" => "live", read, "List Live Folders across spaces (or one space).",
        r#"{"spaceId":"string?"}"#, r#"{"folders":"array"}"#;
    "live.items" => "live", read, "List items currently inside a Live Folder.",
        r#"{"folderId":"string"}"#, r#"{"folderId":"string","items":"array"}"#;
    "live.refresh" => "live", write, "Trigger a refresh of a Live Folder (or a source like 'github' or 'gmail').",
        r#"{"folderId":"string?","source":"string?"}"#, r#"{"refreshed":true}"#;
    "live.rename" => "live", write, "Rename a Live Folder.",
        r#"{"folderId":"string","name":"string"}"#, r#"{"ok":true,"folderId":"string"}"#;
    "live.delete" => "live", write, "Delete a Live Folder.",
        r#"{"folderId":"string"}"#, r#"{"deleted":true,"folderId":"string"}"#;

    // Plugins (Phase 0, kept in catalog)
    "plugins.list" => "plugins", read, "List installed desktop plugins, their status and declared commands.",
        r#"{}"#, r#"{"plugins":"array"}"#;
    "plugins.catalog" => "plugins", read, "List plugins from Bay's signed catalog.",
        r#"{}"#, r#"{"catalog":"array"}"#;
    "plugins.install" => "plugins", write, "Ask Bay to install a plugin from a local package folder or trusted catalog entry.",
        r#"{"id":"string?","path":"string?"}"#, r#"{"status":"string"}"#;
    "plugins.update" => "plugins", write, "Request a plugin update from a local folder, catalog entry or HTTPS metadata URL.",
        r#"{"id":"string?","path":"string?","url":"string?"}"#, r#"{"status":"string"}"#;
    "plugins.remove" => "plugins", write, "Ask Bay to remove an installed plugin.",
        r#"{"id":"string"}"#, r#"{"status":"string"}"#;
    "plugins.dev" => "plugins", write, "Ask Bay to watch an explicitly approved development plugin folder.",
        r#"{"path":"string"}"#, r#"{"status":"string"}"#;
    "plugins.run" => "plugins", write, "Invoke a declared command on an installed plugin with JSON input.",
        r#"{"id":"string","command":"string","input":"any?"}"#, r#"{"value":"any"}"#;

    // 18. Sync & Safe Metadata Summaries (zero secrets)
    "sync.status" => "sync", read, "Read Bay Sync status (never exposes recovery phrases or keys).",
        r#"{}"#, r#"{"enabled":"boolean","status":"object"}"#;
    "sync.now" => "sync", write, "Trigger an immediate sync cycle when Bay Sync is already enabled.",
        r#"{}"#, r#"{"triggered":"boolean"}"#;
    "passwords.summary" => "sites", read, "Return metadata counts of saved credentials only (never returns usernames or passwords).",
        r#"{"spaceId":"string?"}"#, r#"{"count":"integer","neverSavedCount":"integer"}"#;
    "autofill.summary" => "sites", read, "Return metadata counts of autofill profiles and cards only (never returns numbers or personal data).",
        r#"{"spaceId":"string?"}"#, r#"{"addressCount":"integer","cardCount":"integer"}"#;
}

pub fn find(name: &str) -> Option<&'static MethodSpec> {
    ALL_METHODS.iter().find(|spec| spec.name == name)
}

pub fn to_json(
    filter_name: Option<&str>,
    filter_area: Option<&str>,
) -> Result<Value, ControlError> {
    if let Some(name) = filter_name {
        let spec = find(name).ok_or_else(|| ControlError::unknown_method(name))?;
        return Ok(spec_to_json(spec));
    }
    let list: Vec<Value> = ALL_METHODS
        .iter()
        .filter(|spec| filter_area.is_none_or(|area| spec.area == area))
        .map(spec_to_json)
        .collect();
    Ok(json!({ "methods": list }))
}

fn spec_to_json(spec: &MethodSpec) -> Value {
    let params = serde_json::from_str::<Value>(spec.params_schema).unwrap_or_else(|_| json!({}));
    let result = serde_json::from_str::<Value>(spec.result_schema).unwrap_or_else(|_| json!({}));
    json!({
        "name": spec.name,
        "area": spec.area,
        "mutates": spec.mutates,
        "description": spec.description,
        "params": params,
        "result": result,
    })
}
