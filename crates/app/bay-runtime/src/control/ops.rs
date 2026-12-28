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

/// Executes any pure `bay_state::Browser` read or write method.
/// Returns `Ok(None)` when the method must be handled asynchronously by `bay-app` (engine calls,
/// confirmation dialogs, plugins, media, boosts, easels, live folders, sync, commands).
pub fn dispatch_store_method(
    b: &mut Browser,
    method: &str,
    params: &Value,
    facts: &HashMap<String, TabRuntimeFacts>,
) -> Result<Option<OpOutcome>, ControlError> {
    let mut out = match method {
        // Workspace
        "workspace.get" => Some(OpOutcome::ok(workspace_snapshot(b, facts, None))),
        "workspace.tidy" => {
            let wid = resolve_public_window(b, str_opt(params, "windowId"))?;
            let grouped = b.tidy_tabs(&wid, None);
            Some(OpOutcome::ok(
                json!({ "grouped": grouped, "windowId": wid }),
            ))
        }
        "workspace.cleanUp" => {
            let wid = resolve_public_window(b, str_opt(params, "windowId"))?;
            let sid = match str_opt(params, "spaceId") {
                Some(s) => Some(resolve_public_space(b, Some(s))?),
                None => None,
            };
            let inactive = params.get("inactiveForMs").and_then(Value::as_f64);
            let cleaned = b.clean_up_tabs(&wid, inactive, sid.as_deref());
            Some(OpOutcome::ok(
                json!({ "cleaned": cleaned, "windowId": wid }),
            ))
        }
        "workspace.undoSidebar" => {
            let wid = resolve_public_window(b, str_opt(params, "windowId"))?;
            let undone = b.undo_sidebar_edit(&wid).is_some();
            Some(OpOutcome::ok(json!({ "undone": undone, "windowId": wid })))
        }
        // Windows
        "windows.list" => Some(OpOutcome::ok(windows_list(b))),
        "windows.create" => Some(op_windows_create(b, params)?),
        "windows.close" => Some(op_windows_close(b, params)?),
        "windows.focus" => Some(op_windows_focus(b, params)?),
        "windows.setFrame" => Some(op_windows_set_frame(b, params)?),
        "windows.setLayout" => Some(op_windows_set_layout(b, params)?),
        "windows.toggleSidebar" => {
            let wid = resolve_public_window(b, str_opt(params, "windowId"))?;
            b.toggle_sidebar(&wid);
            let win = b
                .windows
                .get(&wid)
                .map(|w| serialize_window(b, w))
                .unwrap_or(Value::Null);
            Some(OpOutcome::ok(json!({ "window": win })))
        }
        "windows.switchSpace" => Some(op_windows_switch_space(b, params)?),
        "windows.mergeAll" => {
            let wid = resolve_public_window(b, str_opt(params, "windowId"))?;
            b.merge_all_windows(&wid);
            let remaining = b.windows.values().filter(|w| !w.incognito).count();
            Some(OpOutcome::ok(json!({
                "windowId": wid,
                "remainingWindows": remaining,
            })))
        }
        // Spaces
        "spaces.list" => Some(OpOutcome::ok(spaces_list(b))),
        "spaces.create" => Some(op_spaces_create(b, params)?),
        "spaces.update" => Some(op_spaces_update(b, params)?),
        "spaces.reorder" => Some(op_spaces_reorder(b, params)?),
        "spaces.switch" => Some(op_spaces_switch(b, params)?),
        "spaces.setDefault" => {
            let sid = resolve_public_space(b, Some(req_str(params, "spaceId")?))?;
            b.set_default_space(&sid);
            Some(OpOutcome::ok(
                json!({ "defaultSpaceId": b.settings.default_space_id() }),
            ))
        }
        // Tabs
        "tabs.list" => {
            let value = tabs_list(
                b,
                str_opt(params, "windowId"),
                str_opt(params, "spaceId"),
                params.get("pinned").and_then(Value::as_bool),
                facts,
                None,
            )?;
            Some(OpOutcome::ok(value))
        }
        "tabs.pinned" => Some(OpOutcome::ok(pinned_list(b, str_opt(params, "spaceId"))?)),
        "tabs.open" => Some(op_tabs_open(b, params, facts)?),
        "tabs.close" => Some(op_tabs_close(b, params)?),
        "tabs.activate" => Some(op_tabs_activate(b, params, facts)?),
        "tabs.navigate" => Some(op_tabs_navigate(b, params, facts)?),
        "tabs.reload" => {
            let tab_id = req_public_tab(b, params, "tabId")?;
            let ignore_cache = params
                .get("ignoreCache")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let cmd = if ignore_cache {
                "reloadIgnoringCache"
            } else {
                "reload"
            };
            Some(OpOutcome::with_effect(
                json!({ "ok": true, "tabId": tab_id }),
                ControlPostEffect::TabCommand {
                    tab_id,
                    command: cmd.to_owned(),
                },
            ))
        }
        "tabs.back" => {
            let tab_id = req_public_tab(b, params, "tabId")?;
            Some(OpOutcome::with_effect(
                json!({ "ok": true, "tabId": tab_id }),
                ControlPostEffect::GoHistory { tab_id, back: true },
            ))
        }
        "tabs.forward" => {
            let tab_id = req_public_tab(b, params, "tabId")?;
            Some(OpOutcome::with_effect(
                json!({ "ok": true, "tabId": tab_id }),
                ControlPostEffect::GoHistory {
                    tab_id,
                    back: false,
                },
            ))
        }
        "tabs.stop" => {
            let tab_id = req_public_tab(b, params, "tabId")?;
            Some(OpOutcome::with_effect(
                json!({ "ok": true, "tabId": tab_id }),
                ControlPostEffect::TabCommand {
                    tab_id,
                    command: "stop".to_owned(),
                },
            ))
        }
        "tabs.duplicate" => {
            let tab_id = req_public_tab(b, params, "tabId")?;
            let new_id = b
                .duplicate_tab(&tab_id)
                .ok_or_else(|| ControlError::failed("Couldn't duplicate tab."))?;
            let tab = b
                .tabs
                .get(&new_id)
                .map(|t| serialize_tab(b, t, facts.get(&new_id)))
                .unwrap_or(Value::Null);
            Some(OpOutcome::ok(json!({ "tab": tab })).with_tabs([tab_id, new_id]))
        }
        "tabs.move" => {
            let tab_id = req_public_tab(b, params, "tabId")?;
            let index = req_usize(params, "index")?;
            b.move_tab(&tab_id, index);
            let tab = b
                .tabs
                .get(&tab_id)
                .map(|t| serialize_tab(b, t, facts.get(&tab_id)))
                .unwrap_or(Value::Null);
            Some(OpOutcome::ok(json!({ "tab": tab })).with_tabs([tab_id]))
        }
        "tabs.moveToSpace" => {
            let tab_id = req_public_tab(b, params, "tabId")?;
            let space_id = resolve_public_space(b, Some(req_str(params, "spaceId")?))?;
            let window_id = match str_opt(params, "windowId") {
                Some(w) => Some(resolve_public_window(b, Some(w))?),
                None => None,
            };
            b.move_tab_to_space(&tab_id, &space_id, window_id.as_deref());
            let tab = b
                .tabs
                .get(&tab_id)
                .map(|t| serialize_tab(b, t, facts.get(&tab_id)))
                .unwrap_or(Value::Null);
            Some(OpOutcome::ok(json!({ "tab": tab })).with_tabs([tab_id]))
        }
        "tabs.moveToWindow" => {
            let ids = req_public_tab_ids(b, params, "tabIds")?;
            let target = match str_opt(params, "windowId") {
                Some(w) => Some(resolve_public_window(b, Some(w))?),
                None => None,
            };
            let dest = b
                .move_tabs_to_window(&ids, target.as_deref())
                .ok_or_else(|| ControlError::failed("Couldn't move tabs to window."))?;
            Some(OpOutcome::ok(json!({ "windowId": dest, "tabIds": ids })).with_tabs(ids))
        }
        "tabs.pin" => {
            let ids = req_public_tab_or_list(b, params)?;
            let pinned = req_bool(params, "pinned")?;
            b.pin_tabs(&ids, pinned);
            Some(OpOutcome::ok(json!({ "tabIds": ids, "pinned": pinned })).with_tabs(ids))
        }
        "tabs.pinRow" => {
            let ids = req_public_tab_or_list(b, params)?;
            let pinned = req_bool(params, "pinned")?;
            let folder_id = str_opt(params, "folderId").map(str::to_owned);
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
                        folder_id: if pinned { Some(fid.clone()) } else { None },
                    },
                );
            } else {
                b.pin_rows(&ids, pinned);
            }
            Some(
                OpOutcome::ok(json!({
                    "tabIds": ids,
                    "pinned": pinned,
                    "folderId": folder_id,
                }))
                .with_tabs(ids),
            )
        }
        "tabs.returnToPinnedUrl" => {
            let tab_id = req_public_tab(b, params, "tabId")?;
            b.return_to_pinned_url(&tab_id);
            let tab = b
                .tabs
                .get(&tab_id)
                .map(|t| serialize_tab(b, t, facts.get(&tab_id)))
                .unwrap_or(Value::Null);
            Some(OpOutcome::ok(json!({ "tab": tab })).with_tabs([tab_id]))
        }
        "tabs.mute" => {
            let tab_id = req_public_tab(b, params, "tabId")?;
            let muted = req_bool(params, "muted")?;
            b.set_muted(std::slice::from_ref(&tab_id), muted);
            let tab = b
                .tabs
                .get(&tab_id)
                .map(|t| serialize_tab(b, t, facts.get(&tab_id)))
                .unwrap_or(Value::Null);
            Some(OpOutcome::ok(json!({ "tab": tab })).with_tabs([tab_id]))
        }
        "tabs.sleep" => {
            let tab_id = req_public_tab(b, params, "tabId")?;
            // The host checks visibility and unsaved input before discarding the page.
            let tab = serialize_tab(b, &b.tabs[&tab_id], facts.get(&tab_id));
            Some(OpOutcome::with_effect(
                json!({ "tab": tab }),
                ControlPostEffect::SleepTab { tab_id },
            ))
        }
        "tabs.wake" => {
            let tab_id = req_public_tab(b, params, "tabId")?;
            b.wake_tab(&tab_id);
            b.tabs[&tab_id].unloaded = None;
            let tab = serialize_tab(b, &b.tabs[&tab_id], facts.get(&tab_id));
            // Even an awake tab can have a pending sleep probe on the host.
            Some(OpOutcome::with_effect(
                json!({ "tab": tab }),
                ControlPostEffect::WakeTab { tab_id },
            ))
        }
        "tabs.update" => Some(op_tabs_update(b, params, facts)?),
        // Groups, Folders & Local Files
        "groups.list" => Some(OpOutcome::ok(groups_list(b, str_opt(params, "spaceId"))?)),
        "groups.create" => Some(op_groups_create(b, params)?),
        "groups.update" => Some(op_groups_update(b, params)?),
        "groups.addTabs" => {
            let gid = req_public_group(b, params, "groupId")?;
            let ids = req_public_tab_ids(b, params, "tabIds")?;
            b.add_tabs_to_group(&gid, &ids);
            let group = b
                .groups
                .get(&gid)
                .map(serialize_group)
                .unwrap_or(Value::Null);
            Some(OpOutcome::ok(json!({ "group": group })).with_group(b, &gid))
        }
        "groups.removeTabs" => {
            let ids = req_public_tab_ids(b, params, "tabIds")?;
            b.remove_tabs_from_group(&ids);
            Some(OpOutcome::ok(json!({ "removed": ids })).with_tabs(ids))
        }
        "groups.ungroup" => {
            let gid = req_public_group(b, params, "groupId")?;
            let out =
                OpOutcome::ok(json!({ "ungrouped": true, "groupId": gid })).with_group(b, &gid);
            b.ungroup(&gid);
            Some(out)
        }
        "groups.close" => {
            let gid = req_public_group(b, params, "groupId")?;
            b.close_group(&gid);
            Some(OpOutcome::ok(json!({ "closed": true, "groupId": gid })))
        }
        "groups.move" => {
            let gid = req_public_group(b, params, "groupId")?;
            let current_pinned = b.groups.get(&gid).is_some_and(|g| g.pinned);
            let pinned = params
                .get("pinned")
                .and_then(Value::as_bool)
                .unwrap_or(current_pinned);
            let before_id = if let Some(bid) = str_opt(params, "beforeId") {
                Some(req_public_tab_id(b, bid)?)
            } else if let Some(index) = params.get("index").and_then(Value::as_u64) {
                let space_id = b.groups.get(&gid).map(|g| g.space_id.clone());
                space_id.and_then(|sid| b.space_tab_ids(&sid).get(index as usize).cloned())
            } else {
                None
            };
            b.move_group(&gid, GroupPlacement { pinned, before_id });
            let group = b
                .groups
                .get(&gid)
                .map(serialize_group)
                .unwrap_or(Value::Null);
            Some(OpOutcome::ok(json!({ "group": group })).with_group(b, &gid))
        }
        "folders.list" => Some(OpOutcome::ok(folders_list(b, str_opt(params, "spaceId"))?)),
        "folders.create" => Some(op_folders_create(b, params)?),
        "folders.update" => Some(op_folders_update(b, params)?),
        "folders.move" => Some(op_folders_move(b, params)?),
        "folders.delete" => {
            let fid = req_public_folder(b, params, "folderId")?;
            b.delete_pinned_folder(&fid);
            Some(OpOutcome::ok(json!({ "deleted": true, "folderId": fid })))
        }
        "localFiles.list" => Some(OpOutcome::ok(local_files_list(
            b,
            str_opt(params, "spaceId"),
        )?)),
        "localFiles.pin" => Some(op_local_files_pin(b, params)?),
        "localFiles.rename" => {
            let id = req_str(params, "id")?;
            let name = req_str(params, "name")?;
            if !b.local_files.contains_key(id) {
                return Err(ControlError::bad_request(format!(
                    "No local file pin '{id}' exists."
                )));
            }
            b.rename_local_file(id, name);
            Some(OpOutcome::ok(json!({ "ok": true, "id": id })))
        }
        "localFiles.remove" => {
            let id = req_str(params, "id")?;
            if !b.local_files.contains_key(id) {
                return Err(ControlError::bad_request(format!(
                    "No local file pin '{id}' exists."
                )));
            }
            b.remove_local_file(id);
            Some(OpOutcome::ok(json!({ "removed": true, "id": id })))
        }
        // Splits & Peeks
        "splits.list" => Some(OpOutcome::ok(splits_list(b, str_opt(params, "spaceId"))?)),
        "splits.create" => Some(op_splits_create(b, params)?),
        "splits.openPane" => Some(op_splits_open_pane(b, params)?),
        "splits.resize" => Some(op_splits_resize(b, params)?),
        "splits.flip" => {
            let sid = req_public_split(b, params, "splitId")?;
            if params
                .get("toggleOrientation")
                .and_then(Value::as_bool)
                .unwrap_or(false)
            {
                b.toggle_split_orientation(&sid);
            } else {
                b.flip_split(&sid);
            }
            let split = b
                .splits
                .get(&sid)
                .map(serialize_split)
                .unwrap_or(Value::Null);
            Some(OpOutcome::ok(json!({ "split": split })).with_split(b, &sid))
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
            Some(out)
        }
        "peeks.list" => Some(OpOutcome::ok(peeks_list(b))),
        "peeks.open" => {
            let from_id = req_public_tab(b, params, "fromTabId")?;
            let url = req_str(params, "url")?;
            let tab_id = b
                .open_peek(&from_id, url, None, None)
                .ok_or_else(|| ControlError::failed("Couldn't open Peek overlay."))?;
            Some(
                OpOutcome::ok(json!({
                    "tabId": tab_id,
                    "fromTabId": from_id,
                }))
                .with_tabs([from_id, tab_id]),
            )
        }
        "peeks.close" => {
            let wid = resolve_public_window(b, str_opt(params, "windowId"))?;
            b.close_peek(&wid);
            Some(OpOutcome::ok(json!({ "closed": true, "windowId": wid })))
        }
        "peeks.keep" => {
            let wid = resolve_public_window(b, str_opt(params, "windowId"))?;
            let tab_id = b.keep_peek(&wid);
            Some(OpOutcome::ok(json!({ "tabId": tab_id, "windowId": wid })).with_tabs(tab_id))
        }
        "peeks.split" => {
            let wid = resolve_public_window(b, str_opt(params, "windowId"))?;
            b.split_peek(&wid);
            Some(OpOutcome::ok(json!({ "split": true, "windowId": wid })))
        }
        // Bookmarks
        "bookmarks.list" => Some(OpOutcome::ok(bookmarks_list(
            b,
            str_opt(params, "spaceId"),
            str_opt(params, "query"),
            params
                .get("limit")
                .and_then(Value::as_u64)
                .map(|n| n as usize),
        )?)),
        "bookmarks.add" => {
            let sid = resolve_public_space(b, str_opt(params, "spaceId"))?;
            let url = req_str(params, "url")?;
            let title = req_str(params, "title")?;
            let parent_id = str_opt(params, "parentId");
            let index = params
                .get("index")
                .and_then(Value::as_u64)
                .map(|n| n as usize);
            let id = b.add_bookmark(&sid, url, title, None, parent_id, index);
            Some(OpOutcome::ok(json!({ "id": id, "spaceId": sid })))
        }
        "bookmarks.addFolder" => {
            let sid = resolve_public_space(b, str_opt(params, "spaceId"))?;
            let title = req_str(params, "title")?;
            let parent_id = str_opt(params, "parentId");
            let index = params
                .get("index")
                .and_then(Value::as_u64)
                .map(|n| n as usize);
            let id = b.add_bookmark_folder(&sid, title, parent_id, index);
            Some(OpOutcome::ok(json!({ "id": id, "spaceId": sid })))
        }
        "bookmarks.update" => {
            let id = req_str(params, "id")?;
            if !b.bookmarks.nodes.contains_key(id) {
                return Err(ControlError::bad_request(format!(
                    "No bookmark '{id}' exists."
                )));
            }
            let title = str_opt(params, "title").map(str::to_owned);
            let url = str_opt(params, "url").map(str::to_owned);
            b.update_bookmark(id, title, url, None);
            Some(OpOutcome::ok(json!({ "ok": true, "id": id })))
        }
        "bookmarks.move" => {
            let id = req_str(params, "id")?;
            let parent_id = req_str(params, "parentId")?;
            if !b.bookmarks.nodes.contains_key(id) {
                return Err(ControlError::bad_request(format!(
                    "No bookmark '{id}' exists."
                )));
            }
            if !b.bookmarks.nodes.contains_key(parent_id) {
                return Err(ControlError::bad_request(format!(
                    "No bookmark folder '{parent_id}' exists."
                )));
            }
            let index = params
                .get("index")
                .and_then(Value::as_u64)
                .map(|n| n as usize);
            b.move_bookmark(id, parent_id, index);
            Some(OpOutcome::ok(json!({ "ok": true, "id": id })))
        }
        "bookmarks.remove" => {
            let id = req_str(params, "id")?;
            if !b.bookmarks.nodes.contains_key(id) {
                return Err(ControlError::bad_request(format!(
                    "No bookmark '{id}' exists."
                )));
            }
            b.remove_bookmark(id);
            Some(OpOutcome::ok(json!({ "removed": true, "id": id })))
        }
        // History mutations (read is async live nn_history_query in bay-app)
        "history.remove" => {
            let sid = resolve_public_space(b, str_opt(params, "spaceId"))?;
            let urls = req_string_array(params, "urls")?;
            let count = urls.len();
            b.remove_history(&sid, &urls);
            Some(OpOutcome::ok(json!({ "removed": count, "spaceId": sid })))
        }
        // Only the desktop engine callback can confirm a history clear.
        "history.clear" => None,
        // Downloads (read & clear are store-based; pause/resume/cancel/reveal handled in bay-app)
        "downloads.list" => {
            let state = str_opt(params, "state");
            let limit = params
                .get("limit")
                .and_then(Value::as_u64)
                .map(|n| n as usize);
            Some(OpOutcome::ok(downloads_list(b, state, limit)))
        }
        "downloads.clear" => {
            let wid = resolve_public_window(b, str_opt(params, "windowId"))?;
            b.clear_downloads(&wid, |_| true);
            Some(OpOutcome::ok(json!({ "cleared": true })))
        }
        // Closed
        "closed.list" => Some(OpOutcome::ok(closed_list(b, str_opt(params, "kind"))?)),
        "closed.restore" => Some(op_closed_restore(b, params)?),
        // Settings & Search
        "settings.get" => Some(OpOutcome::ok(settings_get(b, str_opt(params, "key"))?)),
        "settings.schema" => Some(OpOutcome::ok(settings_schema())),
        "settings.set" => Some(op_settings_set(b, params)?),
        "settings.reset" => Some(op_settings_reset(b, params)?),
        "search.list" => Some(OpOutcome::ok(search_list(b))),
        "search.setDefault" => {
            let id = req_str(params, "id")?;
            if !b.settings.search_engines().iter().any(|e| e.id == id) {
                return Err(ControlError::bad_request(format!(
                    "No search engine '{id}' exists."
                )));
            }
            b.set_search_engine(id);
            Some(OpOutcome::ok(
                json!({ "defaultId": b.settings.search_engine().id }),
            ))
        }
        "search.add" => {
            let input = EngineInput {
                name: req_str(params, "name")?.to_owned(),
                keyword: req_str(params, "keyword")?.to_owned(),
                url: req_str(params, "url")?.to_owned(),
            };
            let id = b
                .add_custom_engine(&input)
                .map_err(ControlError::bad_request)?;
            Some(OpOutcome::ok(json!({ "id": id })))
        }
        "search.update" => {
            let id = req_str(params, "id")?;
            let input = EngineInput {
                name: req_str(params, "name")?.to_owned(),
                keyword: req_str(params, "keyword")?.to_owned(),
                url: req_str(params, "url")?.to_owned(),
            };
            b.update_custom_engine(id, &input)
                .map_err(ControlError::bad_request)?;
            Some(OpOutcome::ok(json!({ "ok": true, "id": id })))
        }
        "search.remove" => {
            let id = req_str(params, "id")?;
            b.remove_custom_engine(id);
            Some(OpOutcome::ok(json!({ "removed": true, "id": id })))
        }
        // Adaptive Dark Mode
        "adaptiveDark.status" => Some(OpOutcome::ok(adaptive_dark_status(b))),
        "adaptiveDark.setGlobal" => {
            let enabled = req_bool(params, "enabled")?;
            b.update_settings([("adaptiveDarkMode".to_owned(), json!(enabled))]);
            Some(OpOutcome::ok(json!({ "enabled": enabled })))
        }
        "adaptiveDark.toggleSite" => {
            let url = req_str(params, "url")?;
            let enabled = b.toggle_adaptive_dark_site(url).map_err(|_| {
                ControlError::bad_request("Invalid site URL for Adaptive Dark Mode.")
            })?;
            Some(OpOutcome::ok(json!({ "enabled": enabled, "url": url })))
        }
        _ => None,
    };
    if let Some(outcome) = &mut out {
        outcome
            .controlled_tabs
            .retain(|id| b.tabs.get(id).is_some_and(|tab| is_public_tab(b, tab)));
    }
    Ok(out)
}

fn op_windows_create(b: &mut Browser, params: &Value) -> Result<OpOutcome, ControlError> {
    if params.get("incognito").and_then(Value::as_bool) == Some(true) {
        return Err(ControlError::refused(
            "Private windows cannot be opened or controlled over the control socket.",
        ));
    }
    let space_id = match str_opt(params, "spaceId") {
        Some(s) => Some(resolve_public_space(b, Some(s))?),
        None => None,
    };
    let small = params
        .get("small")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let background = params
        .get("background")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let url = str_opt(params, "url").map(str::to_owned);
    let frame = parse_frame_opt(params.get("frame"))?;
    let size = parse_size_opt(params.get("size"))?;
    let tab_ids = match params.get("tabIds") {
        Some(_) => req_public_tab_ids(b, params, "tabIds")?,
        None => Vec::new(),
    };
    let id = b.create_window(CreateWindow {
        space_id,
        incognito: false,
        private_context: None,
        url,
        adopt_id: None,
        frame,
        size,
        maximized: None,
        small,
        background,
        tab_ids: tab_ids.clone(),
    });
    let active_tab = b.active_tab_id(&id, None);
    let window = b
        .windows
        .get(&id)
        .map(|w| serialize_window(b, w))
        .unwrap_or(Value::Null);
    Ok(OpOutcome::ok(json!({
        "id": id,
        "window": window,
        "activeTabId": active_tab,
    }))
    .with_tabs(active_tab.into_iter().chain(tab_ids)))
}

fn op_windows_close(b: &mut Browser, params: &Value) -> Result<OpOutcome, ControlError> {
    let wid = resolve_public_window(b, Some(req_str(params, "windowId")?))?;
    b.close_window(&wid);
    Ok(OpOutcome::ok(json!({ "closed": true, "windowId": wid })))
}

fn op_windows_focus(b: &mut Browser, params: &Value) -> Result<OpOutcome, ControlError> {
    let wid = resolve_public_window(b, Some(req_str(params, "windowId")?))?;
    b.set_focused_window(&wid);
    Ok(OpOutcome::with_effect(
        json!({ "focused": true, "windowId": wid }),
        ControlPostEffect::FocusWindow { window_id: wid },
    ))
}

fn op_windows_set_frame(b: &mut Browser, params: &Value) -> Result<OpOutcome, ControlError> {
    let wid = resolve_public_window(b, str_opt(params, "windowId"))?;
    let frame = parse_frame_opt(params.get("frame"))?
        .ok_or_else(|| ControlError::bad_request("frame must be [x, y, width, height]."))?;
    let frame = frame.map(|n| n.0);
    b.set_window_frame(&wid, frame);
    let window = b
        .windows
        .get(&wid)
        .map(|w| serialize_window(b, w))
        .unwrap_or(Value::Null);
    Ok(OpOutcome::with_effect(
        json!({ "window": window }),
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
    if let Some(open) = params.get("sidebarOpen").and_then(Value::as_bool)
        && let Some(w) = b.windows.get(&wid)
        && w.sidebar_open != open
    {
        b.toggle_sidebar(&wid);
    }
    let window = b
        .windows
        .get(&wid)
        .map(|w| serialize_window(b, w))
        .unwrap_or(Value::Null);
    Ok(OpOutcome::ok(json!({ "window": window })))
}

fn op_windows_switch_space(b: &mut Browser, params: &Value) -> Result<OpOutcome, ControlError> {
    let wid = resolve_public_window(b, str_opt(params, "windowId"))?;
    let sid = resolve_public_space(b, Some(req_str(params, "spaceId")?))?;
    if b.windows.get(&wid).is_some_and(|w| w.is_small()) {
        b.switch_little_bay_space(&wid, &sid);
    } else {
        b.switch_space(&wid, &sid);
    }
    let wid = b.window_showing(&wid, &sid);
    let window = b
        .windows
        .get(&wid)
        .map(|w| serialize_window(b, w))
        .unwrap_or(Value::Null);
    Ok(OpOutcome::ok(json!({ "window": window })))
}

fn op_spaces_create(b: &mut Browser, params: &Value) -> Result<OpOutcome, ControlError> {
    let name = req_str(params, "name")?;
    let color = str_opt(params, "color");
    let icon = str_opt(params, "icon");
    let share_with = match str_opt(params, "shareWith") {
        Some(other) => Some(resolve_public_space(b, Some(other))?),
        None => None,
    };
    let theme = parse_space_theme_param(params.get("theme"))?;
    let id = b.create_space(name, color, theme, icon, share_with.as_deref());
    let space = b
        .spaces
        .get(&id)
        .map(|s| serialize_space(b, s))
        .unwrap_or(Value::Null);
    Ok(OpOutcome::ok(json!({ "id": id, "space": space })))
}

fn op_spaces_update(b: &mut Browser, params: &Value) -> Result<OpOutcome, ControlError> {
    let sid = resolve_public_space(b, Some(req_str(params, "spaceId")?))?;
    let patch = SpacePatch {
        name: str_opt(params, "name").map(str::to_owned),
        color: str_opt(params, "color").map(str::to_owned),
        icon: str_opt(params, "icon").map(str::to_owned),
        theme: parse_space_theme_param(params.get("theme"))?,
        follow_site: params.get("followSite").and_then(Value::as_bool),
        clean_up_after_hours: match (params.get("cleanUpPolicy"), params.get("cleanUpAfterHours")) {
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
        },
        folded: params.get("folded").and_then(Value::as_bool),
    };
    b.update_space(&sid, patch);
    let space = b
        .spaces
        .get(&sid)
        .map(|s| serialize_space(b, s))
        .unwrap_or(Value::Null);
    Ok(OpOutcome::ok(json!({ "space": space })))
}

fn op_spaces_reorder(b: &mut Browser, params: &Value) -> Result<OpOutcome, ControlError> {
    let ids = req_string_array(params, "spaceIds")?;
    for id in &ids {
        if is_private_space_id(id) || !b.spaces.contains_key(id) {
            return Err(ControlError::bad_request(format!(
                "No space '{id}' exists."
            )));
        }
    }
    b.reorder_spaces(&ids);
    Ok(OpOutcome::ok(json!({ "spaceOrder": b.space_order })))
}

fn op_spaces_switch(b: &mut Browser, params: &Value) -> Result<OpOutcome, ControlError> {
    let sid = resolve_public_space(b, Some(req_str(params, "spaceId")?))?;
    let wid = resolve_public_window(b, str_opt(params, "windowId"))?;
    if b.windows.get(&wid).is_some_and(|w| w.is_small()) {
        b.switch_little_bay_space(&wid, &sid);
    } else {
        b.switch_space(&wid, &sid);
    }
    let wid = b.window_showing(&wid, &sid);
    let window = b
        .windows
        .get(&wid)
        .map(|w| serialize_window(b, w))
        .unwrap_or(Value::Null);
    let space = b
        .spaces
        .get(&sid)
        .map(|s| serialize_space(b, s))
        .unwrap_or(Value::Null);
    Ok(OpOutcome::ok(json!({ "window": window, "space": space })))
}

fn op_tabs_open(
    b: &mut Browser,
    params: &Value,
    facts: &HashMap<String, TabRuntimeFacts>,
) -> Result<OpOutcome, ControlError> {
    let wid = resolve_public_window(b, str_opt(params, "windowId"))?;
    let space_id = match str_opt(params, "spaceId") {
        Some(s) => Some(resolve_public_space(b, Some(s))?),
        None => None,
    };
    let opener_id = match str_opt(params, "openerId") {
        Some(id) => Some(req_public_tab_id(b, id)?),
        None => None,
    };
    let options = NewTab {
        url: str_opt(params, "url").map(str::to_owned),
        background: params
            .get("background")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        adopt_id: None,
        opener_id,
        space_id,
        pinned: params.get("pinned").and_then(Value::as_bool),
        snapshot: None,
        index: params
            .get("index")
            .and_then(Value::as_u64)
            .map(|n| n as usize),
        wake_adopt_id: None,
    };
    let id = b
        .new_tab(&wid, options)
        .ok_or_else(|| ControlError::failed("Couldn't open tab."))?;
    let tab = b
        .tabs
        .get(&id)
        .map(|t| serialize_tab(b, t, facts.get(&id)))
        .unwrap_or(Value::Null);
    Ok(OpOutcome::ok(json!({ "id": id, "tab": tab })).with_tabs([id]))
}

fn op_tabs_close(b: &mut Browser, params: &Value) -> Result<OpOutcome, ControlError> {
    let ids = req_public_tab_or_list(b, params)?;
    if ids.len() == 1 {
        b.close_tab(&ids[0]);
    } else {
        b.close_tabs(&ids);
    }
    Ok(OpOutcome::ok(json!({ "closed": ids })))
}

fn op_tabs_activate(
    b: &mut Browser,
    params: &Value,
    facts: &HashMap<String, TabRuntimeFacts>,
) -> Result<OpOutcome, ControlError> {
    let tab_id = req_public_tab(b, params, "tabId")?;
    let window_id = match str_opt(params, "windowId") {
        Some(w) => Some(resolve_public_window(b, Some(w))?),
        None => None,
    };
    b.activate(&tab_id, window_id.as_deref());
    let tab = b
        .tabs
        .get(&tab_id)
        .map(|t| serialize_tab(b, t, facts.get(&tab_id)))
        .unwrap_or(Value::Null);
    Ok(OpOutcome::ok(json!({ "tab": tab })).with_tabs([tab_id]))
}

fn op_tabs_navigate(
    b: &mut Browser,
    params: &Value,
    facts: &HashMap<String, TabRuntimeFacts>,
) -> Result<OpOutcome, ControlError> {
    let tab_id = req_public_tab(b, params, "tabId")?;
    let url = req_str(params, "url")?;
    b.navigate(&tab_id, url, true);
    let tab = b
        .tabs
        .get(&tab_id)
        .map(|t| serialize_tab(b, t, facts.get(&tab_id)))
        .unwrap_or(Value::Null);
    Ok(OpOutcome::ok(json!({ "tab": tab })).with_tabs([tab_id]))
}

fn op_tabs_update(
    b: &mut Browser,
    params: &Value,
    facts: &HashMap<String, TabRuntimeFacts>,
) -> Result<OpOutcome, ControlError> {
    let tab_id = req_public_tab(b, params, "tabId")?;
    let zoom = match params.get("zoom") {
        None => None,
        Some(v) => {
            let z = v
                .as_f64()
                .filter(|z| z.is_finite() && *z >= 0.25 && *z <= 5.0)
                .ok_or_else(|| {
                    ControlError::bad_request("zoom must be a number between 0.25 and 5.0.")
                })?;
            Some(z)
        }
    };
    let patch = TabPatch {
        custom_title: opt_nullable_str(params, "customTitle")?,
        custom_icon: opt_nullable_str(params, "customIcon")?,
        pinned_url: opt_nullable_str(params, "pinnedUrl")?,
        zoom,
        ..TabPatch::default()
    };
    b.update_tab(&tab_id, patch, None);
    let tab = b
        .tabs
        .get(&tab_id)
        .map(|t| serialize_tab(b, t, facts.get(&tab_id)))
        .unwrap_or(Value::Null);
    let value = json!({ "tab": tab });
    Ok(match zoom {
        Some(zoom) => OpOutcome::with_effect(value, ControlPostEffect::SetTabZoom { tab_id, zoom }),
        None => OpOutcome::ok(value).with_tabs([tab_id]),
    })
}

fn op_groups_create(b: &mut Browser, params: &Value) -> Result<OpOutcome, ControlError> {
    let tab_ids = req_public_tab_ids(b, params, "tabIds")?;
    let name = str_opt(params, "name");
    let icon = str_opt(params, "icon").map(str::to_owned);
    let color = str_opt(params, "color").map(str::to_owned);
    let pinned = params.get("pinned").and_then(Value::as_bool);
    let id = b
        .create_group(&tab_ids, name, icon, color)
        .ok_or_else(|| ControlError::bad_request("Couldn't create group from those tabs."))?;
    if let Some(pinned) = pinned {
        b.update_group(
            &id,
            GroupPatch {
                pinned: Some(pinned),
                ..GroupPatch::default()
            },
        );
    }
    let group = b
        .groups
        .get(&id)
        .map(serialize_group)
        .unwrap_or(Value::Null);
    Ok(OpOutcome::ok(json!({ "id": id, "group": group })).with_group(b, &id))
}

fn op_groups_update(b: &mut Browser, params: &Value) -> Result<OpOutcome, ControlError> {
    let gid = req_public_group(b, params, "groupId")?;
    let patch = GroupPatch {
        name: str_opt(params, "name").map(str::to_owned),
        icon: opt_nullable_str(params, "icon")?,
        color: opt_nullable_str(params, "color")?,
        collapsed: params.get("collapsed").and_then(Value::as_bool),
        pinned: params.get("pinned").and_then(Value::as_bool),
    };
    b.update_group(&gid, patch);
    let group = b
        .groups
        .get(&gid)
        .map(serialize_group)
        .unwrap_or(Value::Null);
    Ok(OpOutcome::ok(json!({ "group": group })).with_group(b, &gid))
}

fn op_folders_create(b: &mut Browser, params: &Value) -> Result<OpOutcome, ControlError> {
    let name = req_str(params, "name")?;
    let wid = resolve_public_window(b, str_opt(params, "windowId"))?;
    let space_id = match str_opt(params, "spaceId") {
        Some(s) => Some(resolve_public_space(b, Some(s))?),
        None => None,
    };
    let parent_id = match str_opt(params, "parentId") {
        Some(p) => Some(req_public_folder_id(b, p)?),
        None => None,
    };
    let before_id = str_opt(params, "beforeId");
    let tab_ids = match params.get("tabIds") {
        Some(_) => req_public_tab_ids(b, params, "tabIds")?,
        None => Vec::new(),
    };
    let id = b
        .new_pinned_folder(
            &wid,
            &tab_ids,
            name,
            parent_id.as_deref(),
            space_id.as_deref(),
            before_id,
        )
        .ok_or_else(|| ControlError::bad_request("Couldn't create pinned folder."))?;
    let folder = b
        .pinned_folders
        .get(&id)
        .map(|f| serialize_folder(b, f))
        .unwrap_or(Value::Null);
    Ok(OpOutcome::ok(json!({ "id": id, "folder": folder })).with_tabs(tab_ids))
}

fn op_folders_update(b: &mut Browser, params: &Value) -> Result<OpOutcome, ControlError> {
    let fid = req_public_folder(b, params, "folderId")?;
    let name = str_opt(params, "name").map(str::to_owned);
    let icon = opt_nullable_str(params, "icon")?;
    let collapsed = params.get("collapsed").and_then(Value::as_bool);
    b.update_pinned_folder(&fid, name, icon, collapsed);
    let folder = b
        .pinned_folders
        .get(&fid)
        .map(|f| serialize_folder(b, f))
        .unwrap_or(Value::Null);
    Ok(OpOutcome::ok(json!({ "folder": folder })))
}

fn op_folders_move(b: &mut Browser, params: &Value) -> Result<OpOutcome, ControlError> {
    let fid = req_public_folder(b, params, "folderId")?;
    let before_id = str_opt(params, "beforeId");
    let parent_id = match params.get("parentId") {
        None => None,
        Some(Value::Null) => Some(None),
        Some(Value::String(s)) => {
            let pid = req_public_folder_id(b, s)?;
            Some(Some(pid))
        }
        Some(_) => {
            return Err(ControlError::bad_request(
                "parentId must be a string or null.",
            ));
        }
    };
    b.move_pinned_folder(&fid, before_id, parent_id.as_ref().map(|o| o.as_deref()));
    let folder = b
        .pinned_folders
        .get(&fid)
        .map(|f| serialize_folder(b, f))
        .unwrap_or(Value::Null);
    Ok(OpOutcome::ok(json!({ "folder": folder })))
}

fn op_local_files_pin(b: &mut Browser, params: &Value) -> Result<OpOutcome, ControlError> {
    let wid = resolve_public_window(b, str_opt(params, "windowId"))?;
    let sid = match str_opt(params, "spaceId") {
        Some(s) => Some(resolve_public_space(b, Some(s))?),
        None => None,
    };
    let Some(arr) = params.get("files").and_then(Value::as_array) else {
        return Err(ControlError::bad_request("files must be an array."));
    };
    let mut files = Vec::with_capacity(arr.len());
    for item in arr {
        let path = req_str(item, "path")?.to_owned();
        let name = req_str(item, "name")?.to_owned();
        let kind = str_opt(item, "kind").unwrap_or("file").to_owned();
        if kind != "file" && kind != "folder" {
            return Err(ControlError::bad_request(
                "file kind must be 'file' or 'folder'.",
            ));
        }
        files.push(FileDescriptor { path, name, kind });
    }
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
    let split = b
        .splits
        .get(&id)
        .map(serialize_split)
        .unwrap_or(Value::Null);
    Ok(OpOutcome::ok(json!({ "id": id, "split": split })).with_split(b, &id))
}

fn op_splits_open_pane(b: &mut Browser, params: &Value) -> Result<OpOutcome, ControlError> {
    let wid = resolve_public_window(b, str_opt(params, "windowId"))?;
    let anchor_tab_id = match str_opt(params, "anchorTabId") {
        Some(id) => Some(req_public_tab_id(b, id)?),
        None => None,
    };
    let tab_id = match str_opt(params, "tabId") {
        Some(id) => Some(req_public_tab_id(b, id)?),
        None => None,
    };
    let side = super::commands_policy::split_side(params.get("side"))?;
    let (new_tab_id, split_id) = b
        .open_split_pane(
            &wid,
            OpenPane {
                tab_id,
                url: str_opt(params, "url").map(str::to_owned),
                anchor_tab_id,
                side,
                background: params
                    .get("background")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                adopt_id: None,
            },
        )
        .map_err(super::commands_policy::pane_error)?;
    let split = b
        .splits
        .get(&split_id)
        .map(serialize_split)
        .unwrap_or(Value::Null);
    Ok(OpOutcome::ok(json!({
        "id": split_id,
        "tabId": new_tab_id,
        "split": split,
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
    let stack_sizes = shares(params, "stackSizes")?;
    let stack_sizes = match stack_sizes {
        None => None,
        Some(sizes) => {
            let split = &b.splits[&sid];
            let stack = match params.get("stackIndex") {
                None => split.stacks.first(),
                Some(index) => index.as_u64().and_then(|i| split.stack_at(i as usize)),
            }
            .ok_or_else(|| ControlError::bad_request("The split has no such stack."))?;
            Some((stack.index.0 as usize, sizes))
        }
    };
    b.update_split(&sid, sizes, stack_sizes);
    let split = b
        .splits
        .get(&sid)
        .map(serialize_split)
        .unwrap_or(Value::Null);
    Ok(OpOutcome::ok(json!({ "split": split })).with_split(b, &sid))
}

fn op_closed_restore(b: &mut Browser, params: &Value) -> Result<OpOutcome, ControlError> {
    let wid = match str_opt(params, "windowId") {
        Some(w) => Some(resolve_public_window(b, Some(w))?),
        None => None,
    };
    let kind = str_opt(params, "kind").unwrap_or("tab");
    if let Some(id) = str_opt(params, "id") {
        if kind == "cleaned" {
            let tab_id = b.restore_cleaned(Some(id), wid.as_deref());
            return Ok(
                OpOutcome::ok(json!({ "restored": tab_id.is_some(), "tabId": tab_id }))
                    .with_tabs(tab_id),
            );
        }
        b.restore_closed(id, wid.as_deref());
        return Ok(OpOutcome::ok(json!({ "restored": true, "id": id })));
    }
    match kind {
        "window" => {
            b.reopen_closed_window();
            Ok(OpOutcome::ok(json!({ "restored": true, "kind": "window" })))
        }
        "cleaned" => {
            let tab_id = b.restore_cleaned(None, wid.as_deref());
            Ok(
                OpOutcome::ok(json!({ "restored": tab_id.is_some(), "tabId": tab_id }))
                    .with_tabs(tab_id),
            )
        }
        _ => {
            b.reopen_closed(wid.as_deref());
            Ok(OpOutcome::ok(json!({ "restored": true, "kind": "tab" })))
        }
    }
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
        let Some(map) = values.as_object() else {
            return Err(ControlError::bad_request("values must be a JSON object."));
        };
        for (k, v) in map {
            patch.push((k.clone(), v.clone()));
        }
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
        let Some(default_val) = defaults.get(key).cloned() else {
            return Err(ControlError::bad_request(format!(
                "Unknown setting key '{key}'."
            )));
        };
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

pub(super) fn req_str<'a>(v: &'a Value, key: &str) -> Result<&'a str, ControlError> {
    str_opt(v, key)
        .ok_or_else(|| ControlError::bad_request(format!("Parameter '{key}' is required.")))
}

fn req_bool(v: &Value, key: &str) -> Result<bool, ControlError> {
    v.get(key)
        .and_then(Value::as_bool)
        .ok_or_else(|| ControlError::bad_request(format!("Parameter '{key}' must be a boolean.")))
}

fn req_usize(v: &Value, key: &str) -> Result<usize, ControlError> {
    v.get(key)
        .and_then(Value::as_u64)
        .map(|n| n as usize)
        .ok_or_else(|| {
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
    let Some(arr) = v.get(key).and_then(Value::as_array) else {
        return Err(ControlError::bad_request(format!(
            "Parameter '{key}' must be an array of strings."
        )));
    };
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let Some(s) = item.as_str().filter(|s| !s.is_empty()) else {
            return Err(ControlError::bad_request(format!(
                "Parameter '{key}' must contain non-empty strings."
            )));
        };
        out.push(s.to_owned());
    }
    Ok(out)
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
    let id = req_str(v, key)?;
    req_public_tab_id(b, id)
}

fn req_public_tab_ids(b: &Browser, v: &Value, key: &str) -> Result<Vec<String>, ControlError> {
    let raw = req_string_array(v, key)?;
    if raw.is_empty() {
        return Err(ControlError::bad_request(format!(
            "Parameter '{key}' must not be empty."
        )));
    }
    let mut out = Vec::with_capacity(raw.len());
    for id in raw {
        out.push(req_public_tab_id(b, &id)?);
    }
    Ok(out)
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
    let id = req_str(v, key)?;
    req_public_folder_id(b, id)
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

fn req_public_split_id(b: &Browser, id: &str) -> Result<String, ControlError> {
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

fn req_public_split(b: &Browser, v: &Value, key: &str) -> Result<String, ControlError> {
    let id = req_str(v, key)?;
    req_public_split_id(b, id)
}

fn parse_frame_opt(value: Option<&Value>) -> Result<Option<[JsNumber; 4]>, ControlError> {
    let Some(value) = value else {
        return Ok(None);
    };
    if value.is_null() {
        return Ok(None);
    }
    let Some(arr) = value.as_array().filter(|a| a.len() == 4) else {
        return Err(ControlError::bad_request(
            "frame must be [x, y, width, height].",
        ));
    };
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
    let Some(value) = value else {
        return Ok(None);
    };
    if value.is_null() {
        return Ok(None);
    }
    let Some(arr) = value.as_array().filter(|a| a.len() == 2) else {
        return Err(ControlError::bad_request("size must be [width, height]."));
    };
    let w = arr[0]
        .as_f64()
        .filter(|n| n.is_finite() && *n > 0.0)
        .ok_or_else(|| ControlError::bad_request("size width must be positive."))?;
    let h = arr[1]
        .as_f64()
        .filter(|n| n.is_finite() && *n > 0.0)
        .ok_or_else(|| ControlError::bad_request("size height must be positive."))?;
    Ok(Some([JsNumber(w), JsNumber(h)]))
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
    let Some(obj) = value.as_object() else {
        return Err(ControlError::bad_request(
            "theme must be an object or null.",
        ));
    };
    let colors = req_string_array(value, "colors")?;
    if colors.is_empty() || colors.len() > 3 {
        return Err(ControlError::bad_request(
            "theme.colors must have between 1 and 3 colors.",
        ));
    }
    let intensity = obj
        .get("intensity")
        .and_then(Value::as_f64)
        .unwrap_or(0.5)
        .clamp(0.0, 1.0);
    let grain = obj
        .get("grain")
        .and_then(Value::as_f64)
        .unwrap_or(0.3)
        .clamp(0.0, 1.0);
    Ok(Some(Some(SpaceTheme {
        colors,
        intensity: JsNumber(intensity),
        grain: JsNumber(grain),
        extra: Default::default(),
    })))
}
