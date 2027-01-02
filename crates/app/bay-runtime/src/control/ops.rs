//! Pure synchronous `bay_state::Browser` mutation handlers for the native control socket.
//!
//! Each handler validates parameters, enforces private-window invisibility and protected-setting
//! rules, mutates `Browser`, and returns both the JSON reply and any post-mutation effects
//! (`bay-app` executes page/window actions right after `update_store`).

use std::collections::HashMap;

use bay_state::Browser;
use bay_state::model::SpaceTheme;
use bay_state::number::JsNumber;
use bay_state::store::{
    CreateWindow, EngineInput, FileDescriptor, GroupPatch, GroupPlacement, MAX_SPLIT_PANES, NewTab,
    OpenPane, Settings, SpacePatch, TabPatch, TabPlacement,
};
use serde_json::{Value, json};

use super::protocol::ControlError;
use super::workspace::{
    PROTECTED_SETTINGS, TabRuntimeFacts, adaptive_dark_status, bookmarks_list, closed_list,
    downloads_list, folders_list, groups_list, is_private_space_id, is_public_tab,
    local_files_list, peeks_list, pinned_list, resolve_public_space, resolve_public_window,
    search_list, serialize_folder, serialize_group, serialize_space, serialize_split,
    serialize_tab, serialize_window, settings_get, settings_schema, spaces_list, splits_list,
    tabs_list, windows_list, workspace_snapshot,
};

/// Host-side action to perform in `bay-app` immediately after a synchronous store mutation.
#[derive(Clone, Debug, PartialEq)]
pub enum ControlPostEffect {
    FocusWindow { window_id: String },
    SetWindowFrame { window_id: String, frame: [f64; 4] },
    TabCommand { tab_id: String, command: String },
    GoHistory { tab_id: String, back: bool },
    SleepTab { tab_id: String },
    WakeTab { tab_id: String },
    SetTabZoom { tab_id: String, zoom: f64 },
}

/// Result of executing one pure `Browser` control method.
#[derive(Clone, Debug)]
pub struct OpOutcome {
    pub value: Value,
    pub effects: Vec<ControlPostEffect>,
    /// Resolved tab targets for the owning connection. Never serialized into replies.
    pub controlled_tabs: Vec<String>,
}

impl OpOutcome {
    pub fn ok(value: Value) -> Self {
        Self {
            value,
            effects: Vec::new(),
            controlled_tabs: Vec::new(),
        }
    }

    fn with_tabs(mut self, ids: impl IntoIterator<Item = String>) -> Self {
        self.controlled_tabs.extend(ids);
        self
    }

    fn with_group(self, b: &Browser, id: &str) -> Self {
        self.with_tabs(
            b.groups
                .get(id)
                .into_iter()
                .flat_map(|g| g.tab_ids.iter().cloned()),
        )
    }

    fn with_split(self, b: &Browser, id: &str) -> Self {
        self.with_tabs(
            b.splits
                .get(id)
                .into_iter()
                .flat_map(|s| s.tab_ids.iter().cloned()),
        )
    }

    pub fn with_effect(value: Value, effect: ControlPostEffect) -> Self {
        let mut out = Self::ok(value);
        match &effect {
            ControlPostEffect::TabCommand { tab_id, .. }
            | ControlPostEffect::GoHistory { tab_id, .. }
            | ControlPostEffect::SleepTab { tab_id }
            | ControlPostEffect::WakeTab { tab_id }
            | ControlPostEffect::SetTabZoom { tab_id, .. } => {
                out.controlled_tabs.push(tab_id.clone())
            }
            ControlPostEffect::FocusWindow { .. } | ControlPostEffect::SetWindowFrame { .. } => {}
        }
        out.effects.push(effect);
        out
    }
}

fn window_json(b: &Browser, id: &str) -> Value {
    b.windows
        .get(id)
        .map(|w| serialize_window(b, w))
        .unwrap_or(Value::Null)
}

fn space_json(b: &Browser, id: &str) -> Value {
    b.spaces
        .get(id)
        .map(|s| serialize_space(b, s))
        .unwrap_or(Value::Null)
}

fn tab_json(b: &Browser, facts: &HashMap<String, TabRuntimeFacts>, id: &str) -> Value {
    b.tabs
        .get(id)
        .map(|t| serialize_tab(b, t, facts.get(id)))
        .unwrap_or(Value::Null)
}

fn group_json(b: &Browser, id: &str) -> Value {
    b.groups.get(id).map(serialize_group).unwrap_or(Value::Null)
}

fn folder_json(b: &Browser, id: &str) -> Value {
    b.pinned_folders
        .get(id)
        .map(|f| serialize_folder(b, f))
        .unwrap_or(Value::Null)
}

fn split_json(b: &Browser, id: &str) -> Value {
    b.splits.get(id).map(serialize_split).unwrap_or(Value::Null)
}

fn tab_outcome(b: &Browser, facts: &HashMap<String, TabRuntimeFacts>, id: String) -> OpOutcome {
    let tab = tab_json(b, facts, &id);
    OpOutcome::ok(json!({ "tab": tab })).with_tabs([id])
}

fn group_outcome(b: &Browser, id: &str) -> OpOutcome {
    OpOutcome::ok(json!({ "group": group_json(b, id) })).with_group(b, id)
}

fn folder_outcome(b: &Browser, id: &str) -> OpOutcome {
    OpOutcome::ok(json!({ "folder": folder_json(b, id) }))
}

fn split_outcome(b: &Browser, id: &str) -> OpOutcome {
    OpOutcome::ok(json!({ "split": split_json(b, id) })).with_split(b, id)
}

/// Executes any pure `bay_state::Browser` read or write method.
/// Returns `Ok(None)` when the method must be handled asynchronously by `bay-app` (engine calls,
/// confirmation dialogs, plugins, media, boosts, easels, live folders, sync, commands).
pub fn dispatch_store_method(
    b: &mut Browser,
    method: &str,
    params: &Value,
    facts: &HashMap<String, TabRuntimeFacts>,
) -> Result<Option<OpOutcome>, ControlError> {
    // Requires a live renderer/engine callback in bay-app.
    if matches!(method, "workspace.cleanUp" | "history.clear") {
        return Ok(None);
    }
    let mut out = match method {
        // Workspace
        "workspace.get" => OpOutcome::ok(workspace_snapshot(b, facts, None)),
        "workspace.tidy" => {
            let wid = resolve_public_window(b, str_opt(params, "windowId"))?;
            let grouped = b.tidy_tabs(&wid, None);
            OpOutcome::ok(json!({ "grouped": grouped, "windowId": wid }))
        }
        "workspace.undoSidebar" => {
            let wid = resolve_public_window(b, str_opt(params, "windowId"))?;
            let undone = b.undo_sidebar_edit(&wid).is_some();
            OpOutcome::ok(json!({ "undone": undone, "windowId": wid }))
        }
        // Windows
        "windows.list" => OpOutcome::ok(windows_list(b)),
        "windows.create" => op_windows_create(b, params)?,
        "windows.close" => {
            let wid = req_public_window(b, params)?;
            b.close_window(&wid);
            OpOutcome::ok(json!({ "closed": true, "windowId": wid }))
        }
        "windows.focus" => {
            let wid = req_public_window(b, params)?;
            b.set_focused_window(&wid);
            OpOutcome::with_effect(
                json!({ "focused": true, "windowId": wid }),
                ControlPostEffect::FocusWindow { window_id: wid },
            )
        }
        "windows.setFrame" => op_windows_set_frame(b, params)?,
        "windows.setLayout" => op_windows_set_layout(b, params)?,
        "windows.toggleSidebar" => {
            let wid = resolve_public_window(b, str_opt(params, "windowId"))?;
            b.toggle_sidebar(&wid);
            OpOutcome::ok(json!({ "window": window_json(b, &wid) }))
        }
        "windows.switchSpace" => {
            let wid = resolve_public_window(b, str_opt(params, "windowId"))?;
            let sid = req_public_space(b, params)?;
            OpOutcome::ok(json!({ "window": switch_space(b, &wid, &sid) }))
        }
        "windows.mergeAll" => {
            let wid = resolve_public_window(b, str_opt(params, "windowId"))?;
            b.merge_all_windows(&wid);
            let remaining = b.windows.values().filter(|w| !w.incognito).count();
            OpOutcome::ok(json!({ "windowId": wid, "remainingWindows": remaining }))
        }
        // Spaces
        "spaces.list" => OpOutcome::ok(spaces_list(b)),
        "spaces.create" => op_spaces_create(b, params)?,
        "spaces.update" => op_spaces_update(b, params)?,
        "spaces.reorder" => op_spaces_reorder(b, params)?,
        "spaces.switch" => {
            let sid = req_public_space(b, params)?;
            let wid = resolve_public_window(b, str_opt(params, "windowId"))?;
            let window = switch_space(b, &wid, &sid);
            OpOutcome::ok(json!({ "window": window, "space": space_json(b, &sid) }))
        }
        "spaces.setDefault" => {
            let sid = req_public_space(b, params)?;
            b.set_default_space(&sid);
            OpOutcome::ok(json!({ "defaultSpaceId": b.settings.default_space_id() }))
        }
        // Tabs
        "tabs.list" => OpOutcome::ok(tabs_list(
            b,
            str_opt(params, "windowId"),
            str_opt(params, "spaceId"),
            bool_opt(params, "pinned"),
            facts,
            None,
        )?),
        "tabs.pinned" => OpOutcome::ok(pinned_list(b, str_opt(params, "spaceId"))?),
        "tabs.open" => op_tabs_open(b, params, facts)?,
        "tabs.close" => {
            let ids = req_public_tab_or_list(b, params)?;
            if ids.len() == 1 {
                b.close_tab(&ids[0]);
            } else {
                b.close_tabs(&ids);
            }
            OpOutcome::ok(json!({ "closed": ids }))
        }
        "tabs.activate" => {
            let tab_id = req_public_tab(b, params, "tabId")?;
            let window_id = opt_public_window(b, params)?;
            b.activate(&tab_id, window_id.as_deref());
            tab_outcome(b, facts, tab_id)
        }
        "tabs.navigate" => {
            let tab_id = req_public_tab(b, params, "tabId")?;
            b.navigate(&tab_id, req_str(params, "url")?, true);
            tab_outcome(b, facts, tab_id)
        }
        "tabs.reload" | "tabs.stop" => {
            let tab_id = req_public_tab(b, params, "tabId")?;
            let command = match method {
                "tabs.stop" => "stop",
                _ if bool_opt(params, "ignoreCache").unwrap_or(false) => "reloadIgnoringCache",
                _ => "reload",
            };
            OpOutcome::with_effect(
                json!({ "ok": true, "tabId": tab_id }),
                ControlPostEffect::TabCommand {
                    tab_id,
                    command: command.to_owned(),
                },
            )
        }
        "tabs.back" | "tabs.forward" => {
            let tab_id = req_public_tab(b, params, "tabId")?;
            OpOutcome::with_effect(
                json!({ "ok": true, "tabId": tab_id }),
                ControlPostEffect::GoHistory {
                    tab_id,
                    back: method == "tabs.back",
                },
            )
        }
        "tabs.duplicate" => {
            let tab_id = req_public_tab(b, params, "tabId")?;
            let new_id = b
                .duplicate_tab(&tab_id)
                .ok_or_else(|| ControlError::failed("Couldn't duplicate tab."))?;
            let tab = tab_json(b, facts, &new_id);
            OpOutcome::ok(json!({ "tab": tab })).with_tabs([tab_id, new_id])
        }
        "tabs.move" => {
            let tab_id = req_public_tab(b, params, "tabId")?;
            b.move_tab(&tab_id, req_usize(params, "index")?);
            tab_outcome(b, facts, tab_id)
        }
        "tabs.moveToSpace" => {
            let tab_id = req_public_tab(b, params, "tabId")?;
            let space_id = req_public_space(b, params)?;
            let window_id = opt_public_window(b, params)?;
            b.move_tab_to_space(&tab_id, &space_id, window_id.as_deref());
            tab_outcome(b, facts, tab_id)
        }
        "tabs.moveToWindow" => {
            let ids = req_public_tab_ids(b, params, "tabIds")?;
            let target = opt_public_window(b, params)?;
            let dest = b
                .move_tabs_to_window(&ids, target.as_deref())
                .ok_or_else(|| ControlError::failed("Couldn't move tabs to window."))?;
            OpOutcome::ok(json!({ "windowId": dest, "tabIds": ids })).with_tabs(ids)
        }
        "tabs.pin" => {
            let ids = req_public_tab_or_list(b, params)?;
            let pinned = req_bool(params, "pinned")?;
            b.pin_tabs(&ids, pinned);
            OpOutcome::ok(json!({ "tabIds": ids, "pinned": pinned })).with_tabs(ids)
        }
        "tabs.pinRow" => op_tabs_pin_row(b, params)?,
        "tabs.returnToPinnedUrl" => {
            let tab_id = req_public_tab(b, params, "tabId")?;
            b.return_to_pinned_url(&tab_id);
            tab_outcome(b, facts, tab_id)
        }
        "tabs.mute" => {
            let tab_id = req_public_tab(b, params, "tabId")?;
            b.set_muted(std::slice::from_ref(&tab_id), req_bool(params, "muted")?);
            tab_outcome(b, facts, tab_id)
        }
        "tabs.sleep" => {
            let tab_id = req_public_tab(b, params, "tabId")?;
            // The host checks visibility and unsaved input before discarding the page.
            let tab = serialize_tab(b, &b.tabs[&tab_id], facts.get(&tab_id));
            OpOutcome::with_effect(
                json!({ "tab": tab }),
                ControlPostEffect::SleepTab { tab_id },
            )
        }
        "tabs.wake" => {
            let tab_id = req_public_tab(b, params, "tabId")?;
            b.wake_tab(&tab_id);
            b.tabs[&tab_id].unloaded = None;
            let tab = serialize_tab(b, &b.tabs[&tab_id], facts.get(&tab_id));
            // Even an awake tab can have a pending sleep probe on the host.
            OpOutcome::with_effect(json!({ "tab": tab }), ControlPostEffect::WakeTab { tab_id })
        }
        "tabs.update" => op_tabs_update(b, params, facts)?,
        // Groups, Folders & Local Files
        "groups.list" => OpOutcome::ok(groups_list(b, str_opt(params, "spaceId"))?),
        "groups.create" => op_groups_create(b, params)?,
        "groups.update" => op_groups_update(b, params)?,
        "groups.addTabs" => {
            let gid = req_public_group(b, params, "groupId")?;
            let ids = req_public_tab_ids(b, params, "tabIds")?;
            b.add_tabs_to_group(&gid, &ids);
            group_outcome(b, &gid)
        }
        "groups.removeTabs" => {
            let ids = req_public_tab_ids(b, params, "tabIds")?;
            b.remove_tabs_from_group(&ids);
            OpOutcome::ok(json!({ "removed": ids })).with_tabs(ids)
        }
        "groups.ungroup" => {
            let gid = req_public_group(b, params, "groupId")?;
            let out =
                OpOutcome::ok(json!({ "ungrouped": true, "groupId": gid })).with_group(b, &gid);
            b.ungroup(&gid);
            out
        }
        "groups.close" => {
            let gid = req_public_group(b, params, "groupId")?;
            b.close_group(&gid);
            OpOutcome::ok(json!({ "closed": true, "groupId": gid }))
        }
        "groups.move" => op_groups_move(b, params)?,
        "folders.list" => OpOutcome::ok(folders_list(b, str_opt(params, "spaceId"))?),
        "folders.create" => op_folders_create(b, params)?,
        "folders.update" => {
            let fid = req_public_folder(b, params, "folderId")?;
            b.update_pinned_folder(
                &fid,
                opt_str_owned(params, "name"),
                opt_nullable_str(params, "icon")?,
                bool_opt(params, "collapsed"),
            );
            folder_outcome(b, &fid)
        }
        "folders.move" => op_folders_move(b, params)?,
        "folders.delete" => {
            let fid = req_public_folder(b, params, "folderId")?;
            b.delete_pinned_folder(&fid);
            OpOutcome::ok(json!({ "deleted": true, "folderId": fid }))
        }
        "localFiles.list" => OpOutcome::ok(local_files_list(b, str_opt(params, "spaceId"))?),
        "localFiles.pin" => op_local_files_pin(b, params)?,
        "localFiles.rename" => {
            let id = req_str(params, "id")?;
            let name = req_str(params, "name")?;
            check_local_file(b, id)?;
            b.rename_local_file(id, name);
            OpOutcome::ok(json!({ "ok": true, "id": id }))
        }
        "localFiles.remove" => {
            let id = req_str(params, "id")?;
            check_local_file(b, id)?;
            b.remove_local_file(id);
            OpOutcome::ok(json!({ "removed": true, "id": id }))
        }
        // Splits & Peeks
        "splits.list" => OpOutcome::ok(splits_list(b, str_opt(params, "spaceId"))?),
        "splits.create" => op_splits_create(b, params)?,
        "splits.openPane" => op_splits_open_pane(b, params)?,
        "splits.resize" => op_splits_resize(b, params)?,
        "splits.flip" => {
            let sid = req_public_split(b, params, "splitId")?;
            if bool_opt(params, "toggleOrientation").unwrap_or(false) {
                b.toggle_split_orientation(&sid);
            } else {
                b.flip_split(&sid);
            }
            split_outcome(b, &sid)
        }
        "splits.separate" => {
            let mut out = OpOutcome::ok(json!({ "separated": true }));
            match SplitTarget::resolve(b, params)? {
                SplitTarget::Split(id) => {
                    out = out.with_split(b, &id);
                    b.separate_split(&id);
                }
                SplitTarget::Tab(id) => {
                    if let Some(split) = b.split_of(&id) {
                        out = out.with_tabs(split.tab_ids.clone());
                        b.remove_tab_from_split(&id);
                    }
                }
            }
            out
        }
        "peeks.list" => OpOutcome::ok(peeks_list(b)),
        "peeks.open" => {
            let from_id = req_public_tab(b, params, "fromTabId")?;
            let tab_id = b
                .open_peek(&from_id, req_str(params, "url")?, None, None)
                .ok_or_else(|| ControlError::failed("Couldn't open Peek overlay."))?;
            OpOutcome::ok(json!({ "tabId": tab_id, "fromTabId": from_id }))
                .with_tabs([from_id, tab_id])
        }
        "peeks.close" => {
            let wid = resolve_public_window(b, str_opt(params, "windowId"))?;
            b.close_peek(&wid);
            OpOutcome::ok(json!({ "closed": true, "windowId": wid }))
        }
        "peeks.keep" => {
            let wid = resolve_public_window(b, str_opt(params, "windowId"))?;
            let tab_id = b.keep_peek(&wid);
            OpOutcome::ok(json!({ "tabId": tab_id, "windowId": wid })).with_tabs(tab_id)
        }
        "peeks.split" => {
            let wid = resolve_public_window(b, str_opt(params, "windowId"))?;
            b.split_peek(&wid);
            OpOutcome::ok(json!({ "split": true, "windowId": wid }))
        }
        // Bookmarks
        "bookmarks.list" => OpOutcome::ok(bookmarks_list(
            b,
            str_opt(params, "spaceId"),
            str_opt(params, "query"),
            usize_opt(params, "limit"),
        )?),
        "bookmarks.add" => {
            let sid = resolve_public_space(b, str_opt(params, "spaceId"))?;
            let id = b.add_bookmark(
                &sid,
                req_str(params, "url")?,
                req_str(params, "title")?,
                None,
                str_opt(params, "parentId"),
                usize_opt(params, "index"),
            );
            OpOutcome::ok(json!({ "id": id, "spaceId": sid }))
        }
        "bookmarks.addFolder" => {
            let sid = resolve_public_space(b, str_opt(params, "spaceId"))?;
            let id = b.add_bookmark_folder(
                &sid,
                req_str(params, "title")?,
                str_opt(params, "parentId"),
                usize_opt(params, "index"),
            );
            OpOutcome::ok(json!({ "id": id, "spaceId": sid }))
        }
        "bookmarks.update" => {
            let id = req_bookmark(b, params)?;
            b.update_bookmark(
                id,
                opt_str_owned(params, "title"),
                opt_str_owned(params, "url"),
                None,
            );
            OpOutcome::ok(json!({ "ok": true, "id": id }))
        }
        "bookmarks.move" => {
            let id = req_str(params, "id")?;
            if !b.move_bookmark(id, req_str(params, "parentId")?, usize_opt(params, "index")) {
                return Err(ControlError::bad_request(
                    "Cannot move this bookmark into that folder.",
                ));
            }
            OpOutcome::ok(json!({ "ok": true, "id": id }))
        }
        "bookmarks.remove" => {
            let id = req_bookmark(b, params)?;
            b.remove_bookmark(id);
            OpOutcome::ok(json!({ "removed": true, "id": id }))
        }
        // History mutations (read is async live nn_history_query in bay-app)
        "history.remove" => {
            let sid = resolve_public_space(b, str_opt(params, "spaceId"))?;
            let urls = req_string_array(params, "urls")?;
            b.remove_history(&sid, &urls);
            OpOutcome::ok(json!({ "removed": urls.len(), "spaceId": sid }))
        }
        // Downloads (read & clear are store-based; pause/resume/cancel/reveal handled in bay-app)
        "downloads.list" => OpOutcome::ok(downloads_list(
            b,
            str_opt(params, "state"),
            usize_opt(params, "limit"),
        )),
        "downloads.clear" => {
            let wid = resolve_public_window(b, str_opt(params, "windowId"))?;
            b.clear_downloads(&wid, |_| true);
            OpOutcome::ok(json!({ "cleared": true }))
        }
        // Closed
        "closed.list" => OpOutcome::ok(closed_list(b, str_opt(params, "kind"))?),
        "closed.restore" => op_closed_restore(b, params)?,
        // Settings & Search
        "settings.get" => OpOutcome::ok(settings_get(b, str_opt(params, "key"))?),
        "settings.schema" => OpOutcome::ok(settings_schema()),
        "settings.set" => op_settings_set(b, params)?,
        "settings.reset" => op_settings_reset(b, params)?,
        "search.list" => OpOutcome::ok(search_list(b)),
        "search.setDefault" => {
            let id = req_str(params, "id")?;
            if !b.settings.search_engines().iter().any(|e| e.id == id) {
                return Err(ControlError::bad_request(format!(
                    "No search engine '{id}' exists."
                )));
            }
            b.set_search_engine(id);
            OpOutcome::ok(json!({ "defaultId": b.settings.search_engine().id }))
        }
        "search.add" => {
            let id = b
                .add_custom_engine(&req_engine_input(params)?)
                .map_err(ControlError::bad_request)?;
            OpOutcome::ok(json!({ "id": id }))
        }
        "search.update" => {
            let id = req_str(params, "id")?;
            b.update_custom_engine(id, &req_engine_input(params)?)
                .map_err(ControlError::bad_request)?;
            OpOutcome::ok(json!({ "ok": true, "id": id }))
        }
        "search.remove" => {
            let id = req_str(params, "id")?;
            if !b
                .settings
                .value("customSearchEngines")
                .and_then(Value::as_array)
                .is_some_and(|list| list.iter().any(|engine| engine["id"] == id))
            {
                return Err(ControlError::bad_request("No such custom search engine."));
            }
            b.remove_custom_engine(id);
            OpOutcome::ok(json!({ "removed": true, "id": id }))
        }
        // Adaptive Dark Mode
        "adaptiveDark.status" => OpOutcome::ok(adaptive_dark_status(b)),
        "adaptiveDark.setGlobal" => {
            let enabled = req_bool(params, "enabled")?;
            b.update_settings([("adaptiveDarkMode".to_owned(), json!(enabled))]);
            OpOutcome::ok(json!({ "enabled": enabled }))
        }
        "adaptiveDark.toggleSite" => {
            let url = req_str(params, "url")?;
            let enabled = b.toggle_adaptive_dark_site(url).map_err(|_| {
                ControlError::bad_request("Invalid site URL for Adaptive Dark Mode.")
            })?;
            OpOutcome::ok(json!({ "enabled": enabled, "url": url }))
        }
        _ => return Ok(None),
    };
    out.controlled_tabs
        .retain(|id| b.tabs.get(id).is_some_and(|tab| is_public_tab(b, tab)));
    Ok(Some(out))
}

fn op_windows_create(b: &mut Browser, params: &Value) -> Result<OpOutcome, ControlError> {
    if bool_opt(params, "incognito") == Some(true) {
        return Err(ControlError::refused(
            "Private windows cannot be opened or controlled over the control socket.",
        ));
    }
    let space_id = opt_public_space(b, params, "spaceId")?;
    let tab_ids = opt_public_tab_ids(b, params)?;
    let id = b.create_window(CreateWindow {
        space_id,
        incognito: false,
        private_context: None,
        url: opt_str_owned(params, "url"),
        adopt_id: None,
        frame: parse_frame_opt(params.get("frame"))?,
        size: parse_size_opt(params.get("size"))?,
        maximized: None,
        small: bool_opt(params, "small").unwrap_or(false),
        background: bool_opt(params, "background").unwrap_or(false),
        tab_ids: tab_ids.clone(),
    });
    let active_tab = b.active_tab_id(&id, None);
    let window = window_json(b, &id);
    Ok(
        OpOutcome::ok(json!({ "id": id, "window": window, "activeTabId": active_tab }))
            .with_tabs(active_tab.into_iter().chain(tab_ids)),
    )
}

fn op_windows_set_frame(b: &mut Browser, params: &Value) -> Result<OpOutcome, ControlError> {
    let wid = resolve_public_window(b, str_opt(params, "windowId"))?;
    let frame = parse_frame_opt(params.get("frame"))?
        .ok_or_else(|| ControlError::bad_request("frame must be [x, y, width, height]."))?
        .map(|n| n.0);
    b.set_window_frame(&wid, frame);
    Ok(OpOutcome::with_effect(
        json!({ "window": window_json(b, &wid) }),
        ControlPostEffect::SetWindowFrame {
            window_id: wid,
            frame,
        },
    ))
}

fn op_windows_set_layout(b: &mut Browser, params: &Value) -> Result<OpOutcome, ControlError> {
    let wid = resolve_public_window(b, str_opt(params, "windowId"))?;
    if let Some(layout) = str_opt(params, "layout") {
        if !matches!(layout, "sidebar" | "top") {
            return Err(ControlError::bad_request(
                "layout must be 'sidebar' or 'top'.",
            ));
        }
        if let Some(w) = b.windows.get_mut(&wid) {
            w.tab_layout = Some(layout.to_owned());
        }
    }
    if let Some(open) = bool_opt(params, "sidebarOpen")
        && b.windows.get(&wid).is_some_and(|w| w.sidebar_open != open)
    {
        b.toggle_sidebar(&wid);
    }
    Ok(OpOutcome::ok(json!({ "window": window_json(b, &wid) })))
}

/// Shows the space in the window, giving back the window that shows it now.
fn switch_space(b: &mut Browser, wid: &str, sid: &str) -> Value {
    if b.windows.get(wid).is_some_and(|w| w.is_small()) {
        b.switch_little_bay_space(wid, sid);
    } else {
        b.switch_space(wid, sid);
    }
    let wid = b.window_showing(wid, sid);
    window_json(b, &wid)
}

fn op_spaces_create(b: &mut Browser, params: &Value) -> Result<OpOutcome, ControlError> {
    let name = req_str(params, "name")?;
    let share_with = opt_public_space(b, params, "shareWith")?;
    let theme = parse_space_theme_param(params.get("theme"))?;
    let id = b.create_space(
        name,
        str_opt(params, "color"),
        theme,
        str_opt(params, "icon"),
        share_with.as_deref(),
    );
    Ok(OpOutcome::ok(
        json!({ "id": id, "space": space_json(b, &id) }),
    ))
}

fn op_spaces_update(b: &mut Browser, params: &Value) -> Result<OpOutcome, ControlError> {
    let sid = req_public_space(b, params)?;
    let clean_up_after_hours = match (params.get("cleanUpPolicy"), params.get("cleanUpAfterHours"))
    {
        (None, None) => None,
        (Some(_), Some(_)) => {
            return Err(ControlError::bad_request(
                "Specify only one cleanup policy.",
            ));
        }
        (Some(policy), None) => Some(
            serde_json::from_value(policy.clone())
                .map_err(|_| ControlError::bad_request("Invalid cleanUpPolicy."))?,
        ),
        (None, Some(Value::Null)) => Some(bay_state::store::CleanupPolicy::Never),
        (None, Some(v)) => Some(
            v.as_f64()
                .and_then(|h| bay_state::store::CleanupPolicy::after_hours(h).ok())
                .ok_or_else(|| {
                    ControlError::bad_request(
                        "cleanUpAfterHours must be a positive number or null.",
                    )
                })?,
        ),
    };
    b.update_space(
        &sid,
        SpacePatch {
            name: opt_str_owned(params, "name"),
            color: opt_str_owned(params, "color"),
            icon: opt_str_owned(params, "icon"),
            theme: parse_space_theme_param(params.get("theme"))?,
            follow_site: bool_opt(params, "followSite"),
            clean_up_after_hours,
            folded: bool_opt(params, "folded"),
        },
    );
    Ok(OpOutcome::ok(json!({ "space": space_json(b, &sid) })))
}

fn op_spaces_reorder(b: &mut Browser, params: &Value) -> Result<OpOutcome, ControlError> {
    let ids = req_string_array(params, "spaceIds")?;
    let mut seen = std::collections::HashSet::new();
    for id in &ids {
        if !seen.insert(id) {
            return Err(ControlError::bad_request("Repeated space ID."));
        }
        if is_private_space_id(id) || !b.spaces.contains_key(id) {
            return Err(ControlError::bad_request(format!(
                "No space '{id}' exists."
            )));
        }
    }
    b.reorder_spaces(&ids);
    Ok(OpOutcome::ok(json!({ "spaceOrder": b.space_order })))
}

fn op_tabs_open(
    b: &mut Browser,
    params: &Value,
    facts: &HashMap<String, TabRuntimeFacts>,
) -> Result<OpOutcome, ControlError> {
    let wid = resolve_public_window(b, str_opt(params, "windowId"))?;
    let space_id = opt_public_space(b, params, "spaceId")?;
    let opener_id = opt_public_tab(b, params, "openerId")?;
    let id = b
        .new_tab(
            &wid,
            NewTab {
                url: opt_str_owned(params, "url"),
                background: bool_opt(params, "background").unwrap_or(false),
                adopt_id: None,
                opener_id,
                space_id,
                pinned: bool_opt(params, "pinned"),
                snapshot: None,
                index: usize_opt(params, "index"),
                wake_adopt_id: None,
            },
        )
        .ok_or_else(|| ControlError::failed("Couldn't open tab."))?;
    let tab = tab_json(b, facts, &id);
    Ok(OpOutcome::ok(json!({ "id": id, "tab": tab })).with_tabs([id]))
}

fn op_tabs_pin_row(b: &mut Browser, params: &Value) -> Result<OpOutcome, ControlError> {
    let ids = req_public_tab_or_list(b, params)?;
    let pinned = req_bool(params, "pinned")?;
    let folder_id = opt_str_owned(params, "folderId");
    if let Some(ref fid) = folder_id {
        if !b.pinned_folders.contains_key(fid) {
            return Err(ControlError::bad_request(format!(
                "No pinned folder '{fid}' exists."
            )));
        }
        b.place_tabs(
            &ids,
            TabPlacement {
                pinned: false,
                row: Some(pinned),
                before_id: None,
                group_id: None,
                folder_id: pinned.then(|| fid.clone()),
            },
        );
    } else {
        b.pin_rows(&ids, pinned);
    }
    Ok(OpOutcome::ok(json!({
        "tabIds": ids,
        "pinned": pinned,
        "folderId": folder_id,
    }))
    .with_tabs(ids))
}

fn op_tabs_update(
    b: &mut Browser,
    params: &Value,
    facts: &HashMap<String, TabRuntimeFacts>,
) -> Result<OpOutcome, ControlError> {
    let tab_id = req_public_tab(b, params, "tabId")?;
    let zoom = params
        .get("zoom")
        .map(|v| {
            v.as_f64()
                .filter(|z| z.is_finite() && (0.25..=5.0).contains(z))
                .ok_or_else(|| {
                    ControlError::bad_request("zoom must be a number between 0.25 and 5.0.")
                })
        })
        .transpose()?;
    b.update_tab(
        &tab_id,
        TabPatch {
            custom_title: opt_nullable_str(params, "customTitle")?,
            custom_icon: opt_nullable_str(params, "customIcon")?,
            pinned_url: opt_nullable_str(params, "pinnedUrl")?,
            zoom,
            ..TabPatch::default()
        },
        None,
    );
    let value = json!({ "tab": tab_json(b, facts, &tab_id) });
    Ok(match zoom {
        Some(zoom) => OpOutcome::with_effect(value, ControlPostEffect::SetTabZoom { tab_id, zoom }),
        None => OpOutcome::ok(value).with_tabs([tab_id]),
    })
}

fn op_groups_create(b: &mut Browser, params: &Value) -> Result<OpOutcome, ControlError> {
    let tab_ids = req_public_tab_ids(b, params, "tabIds")?;
    let id = b
        .create_group(
            &tab_ids,
            str_opt(params, "name"),
            opt_str_owned(params, "icon"),
            opt_str_owned(params, "color"),
        )
        .ok_or_else(|| ControlError::bad_request("Couldn't create group from those tabs."))?;
    if let Some(pinned) = bool_opt(params, "pinned") {
        b.update_group(
            &id,
            GroupPatch {
                pinned: Some(pinned),
                ..GroupPatch::default()
            },
        );
    }
    Ok(OpOutcome::ok(json!({ "id": id, "group": group_json(b, &id) })).with_group(b, &id))
}

fn op_groups_update(b: &mut Browser, params: &Value) -> Result<OpOutcome, ControlError> {
    let gid = req_public_group(b, params, "groupId")?;
    b.update_group(
        &gid,
        GroupPatch {
            name: opt_str_owned(params, "name"),
            icon: opt_nullable_str(params, "icon")?,
            color: opt_nullable_str(params, "color")?,
            collapsed: bool_opt(params, "collapsed"),
            pinned: bool_opt(params, "pinned"),
        },
    );
    Ok(group_outcome(b, &gid))
}

fn op_groups_move(b: &mut Browser, params: &Value) -> Result<OpOutcome, ControlError> {
    let gid = req_public_group(b, params, "groupId")?;
    let pinned =
        bool_opt(params, "pinned").unwrap_or_else(|| b.groups.get(&gid).is_some_and(|g| g.pinned));
    let before_id = if let Some(bid) = str_opt(params, "beforeId") {
        Some(req_public_tab_id(b, bid)?)
    } else if let Some(index) = usize_opt(params, "index") {
        b.groups
            .get(&gid)
            .map(|g| g.space_id.clone())
            .and_then(|sid| b.space_tab_ids(&sid).get(index).cloned())
    } else {
        None
    };
    b.move_group(&gid, GroupPlacement { pinned, before_id });
    Ok(group_outcome(b, &gid))
}

fn op_folders_create(b: &mut Browser, params: &Value) -> Result<OpOutcome, ControlError> {
    let name = req_str(params, "name")?;
    let wid = resolve_public_window(b, str_opt(params, "windowId"))?;
    let space_id = opt_public_space(b, params, "spaceId")?;
    let parent_id = opt_public_folder(b, params, "parentId")?;
    let tab_ids = opt_public_tab_ids(b, params)?;
    let id = b
        .new_pinned_folder(
            &wid,
            &tab_ids,
            name,
            parent_id.as_deref(),
            space_id.as_deref(),
            str_opt(params, "beforeId"),
        )
        .ok_or_else(|| ControlError::bad_request("Couldn't create pinned folder."))?;
    Ok(OpOutcome::ok(json!({ "id": id, "folder": folder_json(b, &id) })).with_tabs(tab_ids))
}

fn op_folders_move(b: &mut Browser, params: &Value) -> Result<OpOutcome, ControlError> {
    let fid = req_public_folder(b, params, "folderId")?;
    let parent_id = match params.get("parentId") {
        None => None,
        Some(Value::Null) => Some(None),
        Some(Value::String(s)) => Some(Some(req_public_folder_id(b, s)?)),
        Some(_) => {
            return Err(ControlError::bad_request(
                "parentId must be a string or null.",
            ));
        }
    };
    b.move_pinned_folder(
        &fid,
        str_opt(params, "beforeId"),
        parent_id.as_ref().map(|o| o.as_deref()),
    );
    Ok(folder_outcome(b, &fid))
}

fn op_local_files_pin(b: &mut Browser, params: &Value) -> Result<OpOutcome, ControlError> {
    let wid = resolve_public_window(b, str_opt(params, "windowId"))?;
    let sid = opt_public_space(b, params, "spaceId")?;
    let arr = params
        .get("files")
        .and_then(Value::as_array)
        .ok_or_else(|| ControlError::bad_request("files must be an array."))?;
    let files = arr
        .iter()
        .map(|item| {
            let path = req_str(item, "path")?.to_owned();
            let name = req_str(item, "name")?.to_owned();
            let kind = str_opt(item, "kind").unwrap_or("file").to_owned();
            if kind != "file" && kind != "folder" {
                return Err(ControlError::bad_request(
                    "file kind must be 'file' or 'folder'.",
                ));
            }
            Ok(FileDescriptor { path, name, kind })
        })
        .collect::<Result<Vec<_>, ControlError>>()?;
    let ids = b.pin_local_files(&wid, &files, sid.as_deref());
    Ok(OpOutcome::ok(json!({ "ids": ids })))
}

fn op_splits_create(b: &mut Browser, params: &Value) -> Result<OpOutcome, ControlError> {
    let tab_ids = req_public_tab_ids(b, params, "tabIds")?;
    let orientation = str_opt(params, "orientation").unwrap_or("horizontal");
    if !matches!(orientation, "horizontal" | "vertical") {
        return Err(ControlError::bad_request(
            "orientation must be 'horizontal' or 'vertical'.",
        ));
    }
    let id = b.create_split(&tab_ids, orientation).ok_or_else(|| {
        ControlError::bad_request(format!(
            "splits.create requires 2 to {MAX_SPLIT_PANES} non-private tabs in the same space."
        ))
    })?;
    Ok(OpOutcome::ok(json!({ "id": id, "split": split_json(b, &id) })).with_split(b, &id))
}

fn op_splits_open_pane(b: &mut Browser, params: &Value) -> Result<OpOutcome, ControlError> {
    let wid = resolve_public_window(b, str_opt(params, "windowId"))?;
    let anchor_tab_id = opt_public_tab(b, params, "anchorTabId")?;
    let tab_id = opt_public_tab(b, params, "tabId")?;
    let side = super::commands_policy::split_side(params.get("side"))?;
    let (new_tab_id, split_id) = b
        .open_split_pane(
            &wid,
            OpenPane {
                tab_id,
                url: opt_str_owned(params, "url"),
                anchor_tab_id,
                side,
                background: bool_opt(params, "background").unwrap_or(false),
                adopt_id: None,
            },
        )
        .map_err(super::commands_policy::pane_error)?;
    Ok(OpOutcome::ok(json!({
        "id": split_id,
        "tabId": new_tab_id,
        "split": split_json(b, &split_id),
    }))
    .with_split(b, &split_id))
}

/// A parameter that is a list of shares.
fn shares(params: &Value, name: &str) -> Result<Option<Vec<f64>>, ControlError> {
    let Some(value) = params.get(name) else {
        return Ok(None);
    };
    let sizes = value
        .as_array()
        .ok_or_else(|| ControlError::bad_request(format!("{name} must be an array of numbers.")))?;
    sizes
        .iter()
        .map(|size| size.as_f64().filter(|n| n.is_finite() && *n > 0.0))
        .collect::<Option<Vec<f64>>>()
        .map(Some)
        .ok_or_else(|| ControlError::bad_request(format!("{name} must contain positive numbers.")))
}

fn op_splits_resize(b: &mut Browser, params: &Value) -> Result<OpOutcome, ControlError> {
    let sid = req_public_split(b, params, "splitId")?;
    let sizes = shares(params, "sizes")?;
    let stack_sizes = shares(params, "stackSizes")?
        .map(|sizes| {
            let split = &b.splits[&sid];
            let stack = match params.get("stackIndex") {
                None => split.stacks.first(),
                Some(index) => index.as_u64().and_then(|i| split.stack_at(i as usize)),
            }
            .ok_or_else(|| ControlError::bad_request("The split has no such stack."))?;
            Ok((stack.index.0 as usize, sizes))
        })
        .transpose()?;
    b.update_split(&sid, sizes, stack_sizes);
    Ok(split_outcome(b, &sid))
}

fn op_closed_restore(b: &mut Browser, params: &Value) -> Result<OpOutcome, ControlError> {
    let wid = opt_public_window(b, params)?;
    let kind = str_opt(params, "kind").unwrap_or("tab");
    let id = str_opt(params, "id");
    let missing = || ControlError::bad_request("Nothing to restore.");
    if kind == "cleaned" {
        let tab = b.restore_cleaned(id, wid.as_deref()).ok_or_else(missing)?;
        return Ok(OpOutcome::ok(json!({"restored":true,"tabId":tab})).with_tabs([tab]));
    }
    let (restored, reply) = if let Some(id) = id {
        (
            b.restore_closed(id, wid.as_deref()),
            json!({"restored":true,"id":id}),
        )
    } else if kind == "window" {
        (
            b.reopen_closed_window(),
            json!({"restored":true,"kind":"window"}),
        )
    } else {
        (
            b.reopen_closed(wid.as_deref()),
            json!({"restored":true,"kind":"tab"}),
        )
    };
    restored.then(|| OpOutcome::ok(reply)).ok_or_else(missing)
}

fn op_settings_set(b: &mut Browser, params: &Value) -> Result<OpOutcome, ControlError> {
    let mut patch: Vec<(String, Value)> = Vec::new();
    if let Some(raw) = params.get("key") {
        let key = raw
            .as_str()
            .ok_or_else(|| ControlError::bad_request("key must be a string."))?;
        let value = params
            .get("value")
            .cloned()
            .ok_or_else(|| ControlError::bad_request("settings.set with key requires value."))?;
        patch.push((key.to_owned(), value));
    }
    if let Some(values) = params.get("values") {
        let map = values
            .as_object()
            .ok_or_else(|| ControlError::bad_request("values must be a JSON object."))?;
        patch.extend(map.iter().map(|(k, v)| (k.clone(), v.clone())));
    }
    if patch.is_empty() {
        return Err(ControlError::bad_request(
            "settings.set requires key+value or values.",
        ));
    }
    for (k, value) in &mut patch {
        if PROTECTED_SETTINGS.contains(&k.as_str()) {
            return Err(ControlError::refused(format!(
                "Setting '{k}' cannot be changed over the control socket."
            )));
        }
        *value = Settings::descriptor(k)
            .and_then(|setting| setting.decode(value))
            .ok_or_else(|| {
                ControlError::bad_request(format!("Unknown setting or invalid value for '{k}'."))
            })?;
    }
    let updated: Vec<String> = patch.iter().map(|(k, _)| k.clone()).collect();
    b.update_settings(patch);
    Ok(OpOutcome::ok(json!({ "updated": updated })))
}

enum ResetScope<'a> {
    All,
    One(&'a str),
}

impl<'a> ResetScope<'a> {
    fn decode(params: &'a Value) -> Result<Self, ControlError> {
        match params.as_object() {
            Some(fields) if fields.is_empty() => Ok(Self::All),
            Some(fields) if fields.len() == 1 => Ok(Self::One(req_str(params, "key")?)),
            _ => Err(ControlError::bad_request(
                "settings.reset accepts only an optional key.",
            )),
        }
    }
}

fn op_settings_reset(b: &mut Browser, params: &Value) -> Result<OpOutcome, ControlError> {
    let defaults = Settings::defaults();
    if let ResetScope::One(key) = ResetScope::decode(params)? {
        if PROTECTED_SETTINGS.contains(&key) {
            return Err(ControlError::refused(format!(
                "Setting '{key}' cannot be reset over the control socket."
            )));
        }
        let default_val = defaults
            .get(key)
            .cloned()
            .ok_or_else(|| ControlError::bad_request(format!("Unknown setting key '{key}'.")))?;
        b.update_settings([(key.to_owned(), default_val)]);
        return Ok(OpOutcome::ok(json!({ "reset": [key] })));
    }
    let patch: Vec<(String, Value)> = defaults
        .iter()
        .filter(|(k, _)| !PROTECTED_SETTINGS.contains(&k.as_str()))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let keys: Vec<String> = patch.iter().map(|(k, _)| k.clone()).collect();
    b.update_settings(patch);
    Ok(OpOutcome::ok(json!({ "reset": keys })))
}

// --- Parameter validation helpers ---

pub(super) fn str_opt<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str).filter(|s| !s.is_empty())
}

fn opt_str_owned(v: &Value, key: &str) -> Option<String> {
    str_opt(v, key).map(str::to_owned)
}

fn bool_opt(v: &Value, key: &str) -> Option<bool> {
    v.get(key).and_then(Value::as_bool)
}

fn usize_opt(v: &Value, key: &str) -> Option<usize> {
    v.get(key).and_then(Value::as_u64).map(|n| n as usize)
}

pub(super) fn req_str<'a>(v: &'a Value, key: &str) -> Result<&'a str, ControlError> {
    str_opt(v, key)
        .ok_or_else(|| ControlError::bad_request(format!("Parameter '{key}' is required.")))
}

fn req_bool(v: &Value, key: &str) -> Result<bool, ControlError> {
    bool_opt(v, key)
        .ok_or_else(|| ControlError::bad_request(format!("Parameter '{key}' must be a boolean.")))
}

fn req_usize(v: &Value, key: &str) -> Result<usize, ControlError> {
    usize_opt(v, key).ok_or_else(|| {
        ControlError::bad_request(format!("Parameter '{key}' must be a non-negative integer."))
    })
}

fn opt_nullable_str(v: &Value, key: &str) -> Result<Option<Option<String>>, ControlError> {
    match v.get(key) {
        None => Ok(None),
        Some(Value::Null) => Ok(Some(None)),
        Some(Value::String(s)) => Ok(Some(Some(s.clone()))),
        Some(_) => Err(ControlError::bad_request(format!(
            "Parameter '{key}' must be a string or null."
        ))),
    }
}

fn req_string_array(v: &Value, key: &str) -> Result<Vec<String>, ControlError> {
    let arr = v.get(key).and_then(Value::as_array).ok_or_else(|| {
        ControlError::bad_request(format!("Parameter '{key}' must be an array of strings."))
    })?;
    arr.iter()
        .map(|item| {
            item.as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .ok_or_else(|| {
                    ControlError::bad_request(format!(
                        "Parameter '{key}' must contain non-empty strings."
                    ))
                })
        })
        .collect()
}

fn req_public_window(b: &Browser, v: &Value) -> Result<String, ControlError> {
    resolve_public_window(b, Some(req_str(v, "windowId")?))
}

fn opt_public_window(b: &Browser, v: &Value) -> Result<Option<String>, ControlError> {
    str_opt(v, "windowId")
        .map(|w| resolve_public_window(b, Some(w)))
        .transpose()
}

fn req_public_space(b: &Browser, v: &Value) -> Result<String, ControlError> {
    resolve_public_space(b, Some(req_str(v, "spaceId")?))
}

fn opt_public_space(b: &Browser, v: &Value, key: &str) -> Result<Option<String>, ControlError> {
    str_opt(v, key)
        .map(|s| resolve_public_space(b, Some(s)))
        .transpose()
}

fn req_public_tab_id(b: &Browser, id: &str) -> Result<String, ControlError> {
    if b.tabs.get(id).is_some_and(|t| is_public_tab(b, t)) {
        Ok(id.to_owned())
    } else {
        Err(ControlError::bad_request(format!(
            "No non-private tab '{id}' exists."
        )))
    }
}

fn req_public_tab(b: &Browser, v: &Value, key: &str) -> Result<String, ControlError> {
    req_public_tab_id(b, req_str(v, key)?)
}

fn opt_public_tab(b: &Browser, v: &Value, key: &str) -> Result<Option<String>, ControlError> {
    str_opt(v, key)
        .map(|id| req_public_tab_id(b, id))
        .transpose()
}

fn req_public_tab_ids(b: &Browser, v: &Value, key: &str) -> Result<Vec<String>, ControlError> {
    let raw = req_string_array(v, key)?;
    if raw.is_empty() {
        return Err(ControlError::bad_request(format!(
            "Parameter '{key}' must not be empty."
        )));
    }
    raw.iter().map(|id| req_public_tab_id(b, id)).collect()
}

fn opt_public_tab_ids(b: &Browser, v: &Value) -> Result<Vec<String>, ControlError> {
    match v.get("tabIds") {
        Some(_) => req_public_tab_ids(b, v, "tabIds"),
        None => Ok(Vec::new()),
    }
}

fn req_public_tab_or_list(b: &Browser, v: &Value) -> Result<Vec<String>, ControlError> {
    if v.get("tabIds").is_some() {
        req_public_tab_ids(b, v, "tabIds")
    } else {
        Ok(vec![req_public_tab(b, v, "tabId")?])
    }
}

fn req_public_group(b: &Browser, v: &Value, key: &str) -> Result<String, ControlError> {
    let id = req_str(v, key)?;
    if b.groups
        .get(id)
        .is_some_and(|g| !is_private_space_id(&g.space_id))
    {
        Ok(id.to_owned())
    } else {
        Err(ControlError::bad_request(format!(
            "No tab group '{id}' exists."
        )))
    }
}

fn req_public_folder_id(b: &Browser, id: &str) -> Result<String, ControlError> {
    if b.pinned_folders
        .get(id)
        .is_some_and(|f| !is_private_space_id(&f.space_id))
    {
        Ok(id.to_owned())
    } else {
        Err(ControlError::bad_request(format!(
            "No pinned folder '{id}' exists."
        )))
    }
}

fn req_public_folder(b: &Browser, v: &Value, key: &str) -> Result<String, ControlError> {
    req_public_folder_id(b, req_str(v, key)?)
}

fn opt_public_folder(b: &Browser, v: &Value, key: &str) -> Result<Option<String>, ControlError> {
    str_opt(v, key)
        .map(|id| req_public_folder_id(b, id))
        .transpose()
}

fn check_local_file(b: &Browser, id: &str) -> Result<(), ControlError> {
    b.local_files
        .contains_key(id)
        .then_some(())
        .ok_or_else(|| ControlError::bad_request(format!("No local file pin '{id}' exists.")))
}

fn req_bookmark<'a>(b: &Browser, v: &'a Value) -> Result<&'a str, ControlError> {
    let id = req_str(v, "id")?;
    b.bookmarks
        .nodes
        .contains_key(id)
        .then_some(id)
        .ok_or_else(|| ControlError::bad_request(format!("No bookmark '{id}' exists.")))
}

fn req_engine_input(params: &Value) -> Result<EngineInput, ControlError> {
    Ok(EngineInput {
        name: req_str(params, "name")?.to_owned(),
        keyword: req_str(params, "keyword")?.to_owned(),
        url: req_str(params, "url")?.to_owned(),
    })
}

enum SplitTarget {
    Split(String),
    Tab(String),
}

impl SplitTarget {
    fn resolve(b: &Browser, params: &Value) -> Result<Self, ControlError> {
        // Preserve splitId precedence when both selectors are supplied.
        if params.get("splitId").is_some() {
            req_public_split(b, params, "splitId").map(Self::Split)
        } else {
            req_public_tab(b, params, "tabId").map(Self::Tab)
        }
    }
}

fn req_public_split(b: &Browser, v: &Value, key: &str) -> Result<String, ControlError> {
    let id = req_str(v, key)?;
    let ok = b.splits.get(id).is_some_and(|s| {
        s.tab_ids
            .first()
            .and_then(|tid| b.tabs.get(tid))
            .is_some_and(|t| is_public_tab(b, t))
    });
    if ok {
        Ok(id.to_owned())
    } else {
        Err(ControlError::bad_request(format!(
            "No split view '{id}' exists."
        )))
    }
}

fn parse_frame_opt(value: Option<&Value>) -> Result<Option<[JsNumber; 4]>, ControlError> {
    let Some(value) = value.filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let arr = value
        .as_array()
        .filter(|a| a.len() == 4)
        .ok_or_else(|| ControlError::bad_request("frame must be [x, y, width, height]."))?;
    let mut nums = [JsNumber(0.0); 4];
    for (i, v) in arr.iter().enumerate() {
        let n = v
            .as_f64()
            .filter(|n| n.is_finite())
            .ok_or_else(|| ControlError::bad_request("frame entries must be finite numbers."))?;
        if i >= 2 && n <= 0.0 {
            return Err(ControlError::bad_request(
                "frame width and height must be positive.",
            ));
        }
        nums[i] = JsNumber(n);
    }
    Ok(Some(nums))
}

fn parse_size_opt(value: Option<&Value>) -> Result<Option<[JsNumber; 2]>, ControlError> {
    let Some(value) = value.filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let arr = value
        .as_array()
        .filter(|a| a.len() == 2)
        .ok_or_else(|| ControlError::bad_request("size must be [width, height]."))?;
    let pos = |v: &Value, name: &str| {
        v.as_f64()
            .filter(|n| n.is_finite() && *n > 0.0)
            .ok_or_else(|| ControlError::bad_request(format!("size {name} must be positive.")))
    };
    Ok(Some([
        JsNumber(pos(&arr[0], "width")?),
        JsNumber(pos(&arr[1], "height")?),
    ]))
}

fn parse_space_theme_param(
    value: Option<&Value>,
) -> Result<Option<Option<SpaceTheme>>, ControlError> {
    let Some(value) = value else {
        return Ok(None);
    };
    if value.is_null() {
        return Ok(Some(None));
    }
    let obj = value
        .as_object()
        .ok_or_else(|| ControlError::bad_request("theme must be an object or null."))?;
    let colors = req_string_array(value, "colors")?;
    if colors.is_empty() || colors.len() > 3 {
        return Err(ControlError::bad_request(
            "theme.colors must have between 1 and 3 colors.",
        ));
    }
    let unit = |key: &str, default: f64| {
        JsNumber(
            obj.get(key)
                .and_then(Value::as_f64)
                .unwrap_or(default)
                .clamp(0.0, 1.0),
        )
    };
    Ok(Some(Some(SpaceTheme {
        colors,
        intensity: unit("intensity", 0.5),
        grain: unit("grain", 0.3),
        extra: Default::default(),
    })))
}
