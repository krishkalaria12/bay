//! Undo for sidebar edits (store/sidebarUndo.ts): each edit records what it changed in the tabs, lists, groups,
//! folders, spaces, splits and local files, by record, and undo reverses only the fields it changed and no other edit
//! has changed since. Each window has its own stack. The app runs its sidebar edits (closing, moving, pinning,
//! grouping…) through `record_sidebar_edit`; page reports and the automatic clean-up don't go through it.

use std::collections::{HashMap, HashSet};

use indexmap::IndexMap;
use serde_json::{Map, Value, json};

use super::groups::{order_sections, place_block, sync_group_order_ids};
use super::model::is_incognito_space;
use super::splits::sanitize_splits;
use super::{Browser, keep_last};
use crate::model::{LocalFilePin, Navigation, PinnedFolder, Space, SplitView, Tab, TabGroup};

const MAX_EDITS: usize = 50;
/// What changes as a page loads and is looked at: an undo leaves it be.
const RUNTIME_TAB_KEYS: [&str; 4] = ["navigation", "adoptId", "wakeAdoptId", "lastActiveAt"];

#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub key: &'static str,
    pub id: String,
    pub before: Option<Value>,
    pub after: Option<Value>,
}

/// Which tab a window showed for a space before and after an edit.
#[derive(Clone, Debug, PartialEq)]
pub struct ActiveChange {
    pub window_id: String,
    pub space_id: String,
    pub before: Option<String>,
    pub after: Option<String>,
}

/// An edit Undo can reverse: its changes, and the closed, cleaned-up and closed-group entries it made.
#[derive(Clone, Debug, PartialEq)]
pub struct SidebarEdit {
    pub id: String,
    pub changes: Vec<Change>,
    pub closed_ids: Vec<String>,
    pub cleaned_ids: Vec<String>,
    pub group_ids: Vec<String>,
    pub active: Vec<ActiveChange>,
    pub folder_order: Option<(Vec<String>, Vec<String>)>,
    /// An edit outside the store (a Live Folder's) that the app reverses itself: its kind and data.
    pub action: Option<(String, Value)>,
}

/// A tab as JSON with what it holds while the app runs, which the session leaves out.
fn tab_value(t: &Tab) -> Value {
    let mut v = serde_json::to_value(t).unwrap_or(Value::Null);
    if let Some(obj) = v.as_object_mut() {
        if let Some(n) = &t.navigation {
            obj.insert(
                "navigation".into(),
                json!({ "url": n.url, "seq": n.seq, "userInitiated": n.user_initiated }),
            );
        }
        for (key, value) in [("adoptId", &t.adopt_id), ("wakeAdoptId", &t.wake_adopt_id)] {
            if let Some(value) = value {
                obj.insert(key.into(), json!(value));
            }
        }
    }
    v
}

fn tab_from(v: &Value) -> Option<Tab> {
    let mut t: Tab = serde_json::from_value(v.clone()).ok()?;
    let text = |key: &str| v.get(key).and_then(Value::as_str).map(str::to_owned);
    t.adopt_id = text("adoptId");
    t.wake_adopt_id = text("wakeAdoptId");
    t.navigation = v
        .get("navigation")
        .filter(|n| n.is_object())
        .map(|n| Navigation {
            url: n
                .get("url")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            seq: n.get("seq").and_then(Value::as_u64).unwrap_or(0),
            user_initiated: n
                .get("userInitiated")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        });
    t.extra
        .retain(|k, _| !RUNTIME_TAB_KEYS.contains(&k.as_str()));
    Some(t)
}

fn is_record(v: &Option<Value>) -> bool {
    v.as_ref().is_some_and(Value::is_object)
}

/// A newly added saved row that has only loaded or been focused since is still the same item.
fn same_created_tab(current: &Option<Value>, after: &Option<Value>) -> bool {
    let (Some(current), Some(after)) = (current, after) else {
        return false;
    };
    if after.get("pinnedRow").and_then(Value::as_bool) != Some(true)
        || after.get("folderId").is_none_or(Value::is_null)
    {
        return false;
    }
    [
        "id",
        "createdAt",
        "spaceId",
        "pinned",
        "pinnedRow",
        "folderId",
        "pinnedUrl",
        "customTitle",
        "customIcon",
        "kept",
    ]
    .iter()
    .all(|k| current.get(k) == after.get(k))
}

/// Reverses only the fields this edit changed, where no other edit has replaced their value since.
fn reverse_fields(
    current: &Option<Value>,
    before: &Option<Value>,
    after: &Option<Value>,
    key: &str,
) -> Option<Value> {
    if key == "tabs" && before.is_none() && same_created_tab(current, after) {
        return None;
    }
    if !is_record(before) || !is_record(after) || !is_record(current) {
        return if current == after {
            before.clone()
        } else {
            current.clone()
        };
    }
    let (before, after) = (
        before.as_ref().and_then(Value::as_object),
        after.as_ref().and_then(Value::as_object),
    );
    let mut result: Map<String, Value> = current
        .as_ref()
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let fields: Vec<&String> = before
        .into_iter()
        .flat_map(Map::keys)
        .chain(after.into_iter().flat_map(Map::keys))
        .collect();
    let mut seen = HashSet::new();
    for field in fields {
        if !seen.insert(field) || (key == "tabs" && RUNTIME_TAB_KEYS.contains(&field.as_str())) {
            continue;
        }
        let was = before.and_then(|b| b.get(field));
        let now = after.and_then(|a| a.get(field));
        if was == now || result.get(field) != now {
            continue;
        }
        match was {
            Some(v) => {
                result.insert(field.clone(), v.clone());
            }
            None => {
                result.shift_remove(field);
            }
        }
    }
    Some(Value::Object(result))
}

/// New rows opened after the edit stay; a later reorder of the same rows wins over an old undo; closed rows come back.
fn reverse_order(
    current: &[String],
    before: &[String],
    after: &[String],
    belongs: &dyn Fn(&str) -> bool,
) -> Vec<String> {
    let known: HashSet<&str> = before.iter().chain(after).map(String::as_str).collect();
    let mut out: Vec<&str> = current
        .iter()
        .filter(|id| belongs(id))
        .map(String::as_str)
        .collect();
    let prior: Vec<&str> = before
        .iter()
        .filter(|id| belongs(id))
        .map(String::as_str)
        .collect();
    let out_set: HashSet<&str> = out.iter().copied().collect();
    let comparable = out.iter().copied().filter(|id| known.contains(id));
    let expected = after
        .iter()
        .map(String::as_str)
        .filter(|id| out_set.contains(id));
    if comparable.eq(expected) {
        let reordered: Vec<&str> = prior
            .iter()
            .copied()
            .filter(|id| out_set.contains(id))
            .collect();
        let slots: HashSet<&str> = reordered.iter().copied().collect();
        let mut next = reordered.into_iter();
        for slot in out.iter_mut() {
            if slots.contains(*slot)
                && let Some(id) = next.next()
            {
                *slot = id;
            }
        }
    }
    let missing_count = prior.iter().filter(|id| !out_set.contains(*id)).count();
    if missing_count == 0 {
        return out.into_iter().map(str::to_owned).collect();
    }
    // Single-pass O(N) reinsertion:
    // Each contiguous run of missing items before an anchor in `prior` inserts right before that
    // anchor in `out`; a trailing run after the last anchor inserts right after that anchor (or at
    // index 0 if `prior` has no surviving anchors in `out`).
    let mut prepend: Vec<&str> = Vec::new();
    let mut before_anchor: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut after_last_anchor: Option<(&str, Vec<&str>)> = None;
    let mut pending: Vec<&str> = Vec::new();
    let mut last_anchor: Option<&str> = None;
    let mut seen_missing: HashSet<&str> = HashSet::with_capacity(missing_count);
    for &id in &prior {
        if out_set.contains(id) {
            if !pending.is_empty() {
                before_anchor.entry(id).or_default().append(&mut pending);
            }
            last_anchor = Some(id);
        } else if seen_missing.insert(id) {
            pending.push(id);
        }
    }
    if !pending.is_empty() {
        match last_anchor {
            Some(anchor) => after_last_anchor = Some((anchor, pending)),
            None => prepend = pending,
        }
    }
    let mut result = Vec::with_capacity(out.len() + seen_missing.len());
    result.extend(prepend.into_iter().map(str::to_owned));
    for id in out {
        if let Some(run) = before_anchor.remove(id) {
            result.extend(run.into_iter().map(str::to_owned));
        }
        let emit_after = after_last_anchor
            .as_ref()
            .is_some_and(|(anchor, _)| *anchor == id);
        result.push(id.to_owned());
        if emit_after && let Some((_, run)) = after_last_anchor.take() {
            result.extend(run.into_iter().map(str::to_owned));
        }
    }
    result
}

fn snapshot_map<T: Clone>(map: &IndexMap<String, T>) -> Vec<(String, T)> {
    if map.is_empty() {
        return Vec::new();
    }
    map.iter().map(|(k, v)| (k.clone(), v.clone())).collect()
}

fn diff_slice<T: PartialEq>(
    key: &'static str,
    was: &[(String, T)],
    now: &IndexMap<String, T>,
    skip_before: impl Fn(&T) -> bool,
    to_val: impl Fn(&T) -> Value,
    changes: &mut Vec<Change>,
) {
    if was.is_empty() && now.is_empty() {
        return;
    }
    let mut matched = 0usize;
    for (i, (id, prev)) in was.iter().enumerate() {
        let curr = match now.get_index(i) {
            Some((now_id, curr)) if now_id == id => Some(curr),
            _ => now.get(id),
        };
        if let Some(curr) = curr {
            matched += 1;
            if prev == curr || skip_before(prev) {
                continue;
            }
            let b = to_val(prev);
            let a = to_val(curr);
            if b != a {
                changes.push(Change {
                    key,
                    id: id.clone(),
                    before: Some(b),
                    after: Some(a),
                });
            }
        } else if !skip_before(prev) {
            changes.push(Change {
                key,
                id: id.clone(),
                before: Some(to_val(prev)),
                after: None,
            });
        }
    }
    if matched < now.len() {
        let was_keys: HashSet<&str> = was.iter().map(|(k, _)| k.as_str()).collect();
        for (id, curr) in now {
            if !was_keys.contains(id.as_str()) {
                changes.push(Change {
                    key,
                    id: id.clone(),
                    before: None,
                    after: Some(to_val(curr)),
                });
            }
        }
    }
}

fn diff_added_ids<'a>(
    before: &[String],
    after: impl Iterator<Item = &'a str> + Clone,
) -> Vec<String> {
    let mut b_iter = before.iter();
    let mut same = true;
    for id in after.clone() {
        if b_iter.next().map(String::as_str) != Some(id) {
            same = false;
            break;
        }
    }
    if same && b_iter.next().is_none() {
        return Vec::new();
    }
    if before.is_empty() {
        let mut seen = HashSet::new();
        return after
            .filter(|id| seen.insert(*id))
            .map(str::to_owned)
            .collect();
    }
    let was: HashSet<&str> = before.iter().map(String::as_str).collect();
    let mut seen = HashSet::new();
    after
        .filter(|id| !was.contains(id) && seen.insert(*id))
        .map(str::to_owned)
        .collect()
}

fn apply_typed_change<T: serde::Serialize + serde::de::DeserializeOwned>(
    map: &mut IndexMap<String, T>,
    change: &Change,
    key: &str,
    guard: impl Fn(&Value) -> bool,
) {
    let now = map
        .get(&change.id)
        .map(|r| serde_json::to_value(r).unwrap_or(Value::Null));
    let value = reverse_fields(&now, &change.before, &change.after, key);
    if let Some(v) = &value
        && !guard(v)
    {
        return;
    }
    if value == now {
        return;
    }
    match value {
        Some(v) => match serde_json::from_value::<T>(v) {
            Ok(record) => {
                map.insert(change.id.clone(), record);
            }
            Err(_) => {
                map.shift_remove(&change.id);
            }
        },
        None => {
            map.shift_remove(&change.id);
        }
    }
}

impl Browser {
    /// The window an edit belongs to: the one it came from, else the focused one, else the one showing the item.
    pub fn edit_window(&self, origin: Option<&str>, item: Option<&str>) -> Option<String> {
        if let Some(w) = origin.filter(|w| self.windows.contains_key(*w)) {
            return Some(w.to_owned());
        }
        if let Some(f) = self
            .ui
            .focused_window_id
            .as_ref()
            .filter(|f| self.windows.contains_key(*f))
        {
            return Some(f.clone());
        }
        let id = item?;
        let tab = self.tabs.get(id);
        if let Some(t) = tab.filter(|t| self.windows.contains_key(&t.window_id)) {
            return Some(t.window_id.clone());
        }
        let space = tab
            .map(|t| t.space_id.clone())
            .or_else(|| self.pinned_folders.get(id).map(|f| f.space_id.clone()))
            .or_else(|| self.groups.get(id).map(|g| g.space_id.clone()))
            .or_else(|| self.local_files.get(id).map(|f| f.space_id.clone()))
            .or_else(|| self.spaces.contains_key(id).then(|| id.to_owned()));
        self.window_order
            .iter()
            .find(|w| self.windows.get(*w).map(|w| Some(&w.space_id)) == Some(space.as_ref()))
            .cloned()
    }

    /// Runs a sidebar edit and records it for the window's Undo (once, when an edit runs another).
    pub fn record_sidebar_edit<R>(
        &mut self,
        window_id: Option<&str>,
        edit: impl FnOnce(&mut Self) -> R,
    ) -> R {
        if self.undo_depth > 0 {
            return edit(self);
        }
        let Some(window_id) = window_id
            .filter(|w| self.windows.contains_key(*w))
            .map(str::to_owned)
        else {
            return edit(self);
        };
        let before_tabs = snapshot_map(&self.tabs);
        let before_lists = snapshot_map(&self.tab_lists);
        let before_groups = snapshot_map(&self.groups);
        let before_folders = snapshot_map(&self.pinned_folders);
        let before_spaces = snapshot_map(&self.spaces);
        let before_splits = snapshot_map(&self.splits);
        let before_files = snapshot_map(&self.local_files);
        let before_active: Vec<(String, IndexMap<String, String>)> = self
            .windows
            .values()
            .map(|w| (w.id.clone(), w.active_tab_ids.clone()))
            .collect();
        let before_closed: Vec<String> = self.closed_tabs.iter().map(|c| c.id.clone()).collect();
        let before_cleaned: Vec<String> = self
            .cleaned_tabs
            .iter()
            .chain(self.private_cleaned_tabs.values().flatten())
            .map(|c| c.id.clone())
            .collect();
        let before_group_ids: Vec<String> = self
            .closed_groups
            .iter()
            .chain(&self.deleted_groups)
            .map(|c| c.id.clone())
            .collect();
        self.undo_depth += 1;
        let result = edit(self);
        self.undo_depth -= 1;
        if !self.windows.contains_key(&window_id) {
            return result;
        }
        let mut changes = Vec::new();
        // Dismissed temporary children have no list entry or independent lifetime to restore.
        diff_slice(
            "tabs",
            &before_tabs,
            &self.tabs,
            |t| t.peek_of.is_some(),
            tab_value,
            &mut changes,
        );
        diff_slice(
            "tabLists",
            &before_lists,
            &self.tab_lists,
            |_| false,
            |ids| json!(ids),
            &mut changes,
        );
        diff_slice(
            "groups",
            &before_groups,
            &self.groups,
            |_| false,
            |v| serde_json::to_value(v).unwrap_or(Value::Null),
            &mut changes,
        );
        diff_slice(
            "pinnedFolders",
            &before_folders,
            &self.pinned_folders,
            |_| false,
            |v| serde_json::to_value(v).unwrap_or(Value::Null),
            &mut changes,
        );
        diff_slice(
            "spaces",
            &before_spaces,
            &self.spaces,
            |_| false,
            |v| serde_json::to_value(v).unwrap_or(Value::Null),
            &mut changes,
        );
        diff_slice(
            "splits",
            &before_splits,
            &self.splits,
            |_| false,
            |v| serde_json::to_value(v).unwrap_or(Value::Null),
            &mut changes,
        );
        diff_slice(
            "localFiles",
            &before_files,
            &self.local_files,
            |_| false,
            |v| serde_json::to_value(v).unwrap_or(Value::Null),
            &mut changes,
        );
        let folder_order = (!before_folders
            .iter()
            .map(|(k, _)| k)
            .eq(self.pinned_folders.keys()))
        .then(|| {
            (
                before_folders.iter().map(|(k, _)| k.clone()).collect(),
                self.pinned_folders.keys().cloned().collect(),
            )
        });
        if changes.is_empty() && folder_order.is_none() {
            return result;
        }
        let mut active = Vec::new();
        for (wid, was) in before_active {
            let Some(now) = self.windows.get(&wid) else {
                continue;
            };
            if was == now.active_tab_ids {
                continue;
            }
            for (space, b) in &was {
                let a = now.active_tab_ids.get(space);
                if Some(b) != a {
                    active.push(ActiveChange {
                        window_id: wid.clone(),
                        space_id: space.clone(),
                        before: Some(b.clone()),
                        after: a.cloned(),
                    });
                }
            }
            for (space, a) in &now.active_tab_ids {
                if !was.contains_key(space) {
                    active.push(ActiveChange {
                        window_id: wid.clone(),
                        space_id: space.clone(),
                        before: None,
                        after: Some(a.clone()),
                    });
                }
            }
        }
        let closed_ids = diff_added_ids(
            &before_closed,
            self.closed_tabs.iter().map(|c| c.id.as_str()),
        );
        let cleaned_ids = diff_added_ids(
            &before_cleaned,
            self.cleaned_tabs
                .iter()
                .chain(self.private_cleaned_tabs.values().flatten())
                .map(|c| c.id.as_str()),
        );
        let group_ids = diff_added_ids(
            &before_group_ids,
            self.closed_groups
                .iter()
                .chain(&self.deleted_groups)
                .map(|c| c.id.as_str()),
        );
        let entry = SidebarEdit {
            id: self.new_id("undo"),
            changes,
            closed_ids,
            cleaned_ids,
            group_ids,
            active,
            folder_order,
            action: None,
        };
        let stack = self.sidebar_undo.entry(window_id).or_default();
        stack.push(entry);
        keep_last(stack, MAX_EDITS);
        result
    }

    /// An edit outside the store that the app reverses itself (`kind`, `data`), on the window's Undo stack.
    pub fn push_sidebar_undo(&mut self, window_id: &str, kind: &str, data: Value) {
        if self.undo_depth > 0 || !self.windows.contains_key(window_id) {
            return;
        }
        let entry = SidebarEdit {
            id: self.new_id("undo"),
            changes: Vec::new(),
            closed_ids: Vec::new(),
            cleaned_ids: Vec::new(),
            group_ids: Vec::new(),
            active: Vec::new(),
            folder_order: None,
            action: Some((kind.to_owned(), data)),
        };
        let stack = self.sidebar_undo.entry(window_id.to_owned()).or_default();
        stack.push(entry);
        keep_last(stack, MAX_EDITS);
    }

    /// Undoes the window's last sidebar edit; whether there was one. An outside edit's action is returned for the app
    /// to reverse.
    pub fn undo_sidebar_edit(&mut self, window_id: &str) -> Option<Option<(String, Value)>> {
        if !self.windows.contains_key(window_id) {
            return None;
        }
        let edit = self.sidebar_undo.get_mut(window_id)?.pop()?;
        if edit.action.is_some() {
            return Some(edit.action);
        }
        let mut has_tabs = false;
        let mut has_tab_lists = false;
        let mut has_groups = false;
        let mut has_folders = false;
        let mut has_spaces = false;
        let mut has_splits = false;
        let mut has_local_files = false;
        for c in &edit.changes {
            match c.key {
                "tabs" => has_tabs = true,
                "tabLists" => has_tab_lists = true,
                "groups" => has_groups = true,
                "pinnedFolders" => has_folders = true,
                "spaces" => has_spaces = true,
                "splits" => has_splits = true,
                "localFiles" => has_local_files = true,
                _ => {}
            }
        }
        let before_folder_order: Option<Vec<String>> = edit
            .folder_order
            .is_some()
            .then(|| self.pinned_folders.keys().cloned().collect());
        let pre_groups: Vec<(String, Vec<String>)> = if has_groups {
            self.groups
                .iter()
                .map(|(gid, g)| (gid.clone(), g.tab_ids.clone()))
                .collect()
        } else {
            Vec::new()
        };
        let private_spaces: HashSet<String> = if has_tabs {
            self.windows
                .values()
                .filter(|w| w.incognito)
                .map(|w| w.space_id.clone())
                .collect()
        } else {
            HashSet::new()
        };
        let window_private = self.windows[window_id].incognito;
        fn space_of(v: &Value) -> &str {
            v.get("spaceId").and_then(Value::as_str).unwrap_or_default()
        }

        // Track structural tab mutations so metadata-only undos (e.g. rename) skip full-store passes.
        let mut tab_added_or_removed = false;
        let mut tab_space_changed = false;
        let mut tab_pin_or_folder_changed = false;
        let mut dirty_lists: HashSet<String> = HashSet::new();
        let mut live_added: Vec<String> = Vec::new();
        let mut live_removed: Vec<String> = Vec::new();

        // Apply changes directly to each map in RECORDS order (tabs, groups, pinnedFolders, spaces, splits, localFiles).
        if has_tabs {
            for change in edit.changes.iter().filter(|c| c.key == "tabs") {
                let prev_tab = self.tabs.get(&change.id);
                let prev_list_key = prev_tab.map(|t| self.tab_list_key(t));
                let prev_meta = prev_tab.map(|t| {
                    (
                        t.space_id.clone(),
                        t.window_id.clone(),
                        t.pinned,
                        t.pinned_row,
                        t.folder_id.clone(),
                    )
                });
                let now = prev_tab.map(tab_value);
                let mut value = reverse_fields(&now, &change.before, &change.after, "tabs");
                if let Some(v) = &value {
                    let space = space_of(v);
                    if !self.spaces.contains_key(space)
                        && !(is_incognito_space(space) && private_spaces.contains(space))
                    {
                        continue;
                    }
                }
                let loaded_before = change.before.as_ref().is_some_and(|b| {
                    b.get("navigation").is_some_and(|n| !n.is_null()) || b.get("adoptId").is_some()
                });
                let unloaded = |v: &Option<Value>| {
                    v.as_ref()
                        .and_then(|v| v.get("unloaded"))
                        .and_then(Value::as_bool)
                        == Some(true)
                };
                let unloaded_close = loaded_before && unloaded(&change.after) && unloaded(&now);
                if value.is_some() && (now.is_none() || unloaded_close) {
                    let mut v = value.unwrap();
                    if !self.spaces.contains_key(space_of(&v)) && !window_private {
                        continue;
                    }
                    let id = v
                        .get("id")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned();
                    let own = v
                        .get("windowId")
                        .and_then(Value::as_str)
                        .filter(|w| self.windows.contains_key(*w))
                        .map(str::to_owned);
                    if let Some(obj) = v.as_object_mut() {
                        obj.insert(
                            "windowId".into(),
                            json!(own.unwrap_or_else(|| window_id.to_owned())),
                        );
                        obj.shift_remove("navigation");
                        obj.shift_remove("adoptId");
                        obj.insert("wakeAdoptId".into(), json!(format!("restore:{id}")));
                        obj.insert("unloaded".into(), json!(true));
                    }
                    value = Some(v);
                } else if value == now {
                    continue;
                }
                let next_tab = value.as_ref().and_then(tab_from);
                match next_tab {
                    Some(t) => {
                        let new_list_key = self.tab_list_key(&t);
                        match prev_meta {
                            None => {
                                tab_added_or_removed = true;
                                tab_pin_or_folder_changed = true;
                                dirty_lists.insert(new_list_key);
                                live_added.push(change.id.clone());
                            }
                            Some((pspace, pwin, ppin, prow, pfolder)) => {
                                if pspace != t.space_id {
                                    tab_space_changed = true;
                                    tab_pin_or_folder_changed = true;
                                }
                                if ppin != t.pinned
                                    || prow != t.pinned_row
                                    || pfolder != t.folder_id
                                {
                                    tab_pin_or_folder_changed = true;
                                }
                                if pspace != t.space_id
                                    || pwin != t.window_id
                                    || ppin != t.pinned
                                    || prow != t.pinned_row
                                    || pfolder != t.folder_id
                                {
                                    if let Some(prev_key) = prev_list_key {
                                        dirty_lists.insert(prev_key);
                                    }
                                    dirty_lists.insert(new_list_key);
                                }
                            }
                        }
                        self.tabs.insert(change.id.clone(), t);
                    }
                    None => {
                        if prev_meta.is_some() {
                            tab_added_or_removed = true;
                            tab_pin_or_folder_changed = true;
                            if let Some(prev_key) = prev_list_key {
                                dirty_lists.insert(prev_key);
                            }
                            live_removed.push(change.id.clone());
                            self.tabs.shift_remove(&change.id);
                        }
                    }
                }
            }
        }
        if has_groups {
            for change in edit.changes.iter().filter(|c| c.key == "groups") {
                apply_typed_change::<TabGroup>(&mut self.groups, change, "groups", |_| true);
            }
        }
        if has_folders {
            for change in edit.changes.iter().filter(|c| c.key == "pinnedFolders") {
                apply_typed_change::<PinnedFolder>(
                    &mut self.pinned_folders,
                    change,
                    "pinnedFolders",
                    |_| true,
                );
            }
        }
        if has_spaces {
            for change in edit.changes.iter().filter(|c| c.key == "spaces") {
                // A deleted space is never recreated: its native profile may be gone already.
                if !self.spaces.contains_key(&change.id) {
                    continue;
                }
                apply_typed_change::<Space>(&mut self.spaces, change, "spaces", |_| true);
            }
        }
        if has_splits {
            for change in edit.changes.iter().filter(|c| c.key == "splits") {
                apply_typed_change::<SplitView>(&mut self.splits, change, "splits", |_| true);
            }
        }
        if has_local_files {
            let spaces = &self.spaces;
            for change in edit.changes.iter().filter(|c| c.key == "localFiles") {
                apply_typed_change::<LocalFilePin>(
                    &mut self.local_files,
                    change,
                    "localFiles",
                    |v| spaces.contains_key(space_of(v)),
                );
            }
        }
        if has_folders || has_spaces || tab_pin_or_folder_changed || edit.folder_order.is_some() {
            self.prune_pinned_folders();
        }
        if let (Some((before, after)), Some(currently)) = (&edit.folder_order, &before_folder_order)
        {
            let order = reverse_order(currently, before, after, &|id| {
                self.pinned_folders.contains_key(id)
            });
            let mut rest = std::mem::take(&mut self.pinned_folders);
            self.pinned_folders = order
                .iter()
                .filter_map(|id| rest.shift_remove(id).map(|f| (id.clone(), f)))
                .collect();
            self.pinned_folders.extend(rest);
        }
        // A newer group assignment wins when undoing a close brings back an older group.
        if has_groups || tab_pin_or_folder_changed {
            let mut owners: HashMap<String, String> = HashMap::new();
            if has_groups {
                for (gid, pre_tab_ids) in &pre_groups {
                    if let Some(current_group) = self.groups.get(gid) {
                        let current_members: HashSet<&str> =
                            current_group.tab_ids.iter().map(String::as_str).collect();
                        for id in pre_tab_ids {
                            if current_members.contains(id.as_str()) {
                                owners.insert(id.clone(), gid.clone());
                            }
                        }
                    }
                }
            } else {
                for (gid, g) in &self.groups {
                    for id in &g.tab_ids {
                        owners.insert(id.clone(), gid.clone());
                    }
                }
            }
            let mut reconciled: IndexMap<String, TabGroup> =
                IndexMap::with_capacity(self.groups.len());
            for g in self.groups.values() {
                let tab_ids: Vec<String> = g
                    .tab_ids
                    .iter()
                    .filter(|id| {
                        self.tabs
                            .get(*id)
                            .is_some_and(|t| t.space_id == g.space_id && !t.pinned_page())
                            && owners.get(*id).is_none_or(|o| *o == g.id)
                    })
                    .cloned()
                    .collect();
                if tab_ids.is_empty() || (g.auto_ungroup == Some(true) && tab_ids.len() < 2) {
                    continue;
                }
                for id in &tab_ids {
                    owners.insert(id.clone(), g.id.clone());
                }
                reconciled.insert(
                    g.id.clone(),
                    TabGroup {
                        tab_ids,
                        ..g.clone()
                    },
                );
            }
            self.groups = reconciled;
        }
        if has_tab_lists {
            for c in edit.changes.iter().filter(|c| c.key == "tabLists") {
                let list = |v: &Option<Value>| -> Vec<String> {
                    v.as_ref()
                        .and_then(Value::as_array)
                        .map(|a| {
                            a.iter()
                                .filter_map(|x| x.as_str().map(str::to_owned))
                                .collect()
                        })
                        .unwrap_or_default()
                };
                let belongs = |id: &str| {
                    self.tabs
                        .get(id)
                        .is_some_and(|t| self.tab_list_key(t) == c.id)
                };
                let now = self.tab_lists.get(&c.id).cloned().unwrap_or_default();
                let next = reverse_order(&now, &list(&c.before), &list(&c.after), &belongs);
                self.tab_lists.insert(c.id.clone(), next);
                dirty_lists.insert(c.id.clone());
            }
        }
        let all_lists_dirty = has_groups || has_folders || edit.folder_order.is_some();
        if all_lists_dirty || !dirty_lists.is_empty() {
            let tab_to_group: HashMap<&str, usize> = if self.groups.is_empty() {
                HashMap::new()
            } else {
                let mut m = HashMap::new();
                for (gi, g) in self.groups.values().enumerate() {
                    for id in &g.tab_ids {
                        m.entry(id.as_str()).or_insert(gi);
                    }
                }
                m
            };
            let mut tab_lists = std::mem::take(&mut self.tab_lists);
            for (key, ids) in tab_lists.iter_mut() {
                if !all_lists_dirty && !dirty_lists.contains(key.as_str()) {
                    continue;
                }
                let mut ordered: Vec<String> = ids
                    .iter()
                    .filter(|id| {
                        self.tabs
                            .get(*id)
                            .is_some_and(|t| self.tab_list_key(t) == *key)
                    })
                    .cloned()
                    .collect();
                if !tab_to_group.is_empty() && ordered.len() > 1 {
                    // Only groups whose members aren't already contiguous need `place_block`.
                    // Because reconciled groups are disjoint, moving an earlier non-contiguous
                    // group can never split an already-contiguous group.
                    let mut spans: HashMap<usize, (usize, usize, usize)> = HashMap::new();
                    for (pos, id) in ordered.iter().enumerate() {
                        if let Some(&gi) = tab_to_group.get(id.as_str()) {
                            spans
                                .entry(gi)
                                .and_modify(|(count, _, max_pos)| {
                                    *count += 1;
                                    *max_pos = pos;
                                })
                                .or_insert((1, pos, pos));
                        }
                    }
                    let mut non_contiguous: Vec<usize> = spans
                        .into_iter()
                        .filter_map(|(gi, (count, min_pos, max_pos))| {
                            (count >= 2 && max_pos - min_pos + 1 != count).then_some(gi)
                        })
                        .collect();
                    non_contiguous.sort_unstable();
                    for gi in non_contiguous {
                        if let Some((_, g)) = self.groups.get_index(gi) {
                            let member_set: HashSet<&str> =
                                g.tab_ids.iter().map(String::as_str).collect();
                            let members: Vec<String> = ordered
                                .iter()
                                .filter(|id| member_set.contains(id.as_str()))
                                .cloned()
                                .collect();
                            if !members.is_empty() {
                                ordered = place_block(&ordered, &members, None);
                            }
                        }
                    }
                }
                ordered = order_sections(&ordered, &self.tabs, &self.groups, &self.pinned_folders);
                *ids = ordered;
            }
            tab_lists.retain(|_, ids| !ids.is_empty());
            self.tab_lists = tab_lists;
            for (key, ids) in &self.tab_lists {
                if !all_lists_dirty && !dirty_lists.contains(key.as_str()) {
                    continue;
                }
                sync_group_order_ids(&mut self.groups, ids);
            }
        }
        if !self.peeks.is_empty() {
            for parent in self.peeks.keys().cloned().collect::<Vec<_>>() {
                self.follow_peek_parent(&parent);
            }
        }
        if tab_added_or_removed {
            for id in live_removed {
                if !self.tabs.contains_key(&id) {
                    self.live.remove(&id);
                }
            }
            for id in live_added {
                if self.tabs.contains_key(&id) {
                    self.live.entry(id).or_default();
                }
            }
        }
        if !self.splits.is_empty() && (has_splits || tab_added_or_removed || tab_space_changed) {
            self.splits = sanitize_splits(&self.splits, &self.tabs);
        }
        if !edit.closed_ids.is_empty() {
            let closed: HashSet<&str> = edit.closed_ids.iter().map(String::as_str).collect();
            self.closed_tabs.retain(|c| !closed.contains(c.id.as_str()));
        }
        if !edit.cleaned_ids.is_empty() {
            let cleaned: HashSet<&str> = edit.cleaned_ids.iter().map(String::as_str).collect();
            self.cleaned_tabs
                .retain(|c| !cleaned.contains(c.id.as_str()));
            for list in self.private_cleaned_tabs.values_mut() {
                list.retain(|c| !cleaned.contains(c.id.as_str()));
            }
        }
        if !edit.group_ids.is_empty() {
            let groups: HashSet<&str> = edit.group_ids.iter().map(String::as_str).collect();
            self.closed_groups
                .retain(|c| !groups.contains(c.id.as_str()));
            self.deleted_groups
                .retain(|c| !groups.contains(c.id.as_str()));
        }
        for a in &edit.active {
            let Some(w) = self.windows.get(&a.window_id) else {
                continue;
            };
            let Some(before) = a.before.as_ref().filter(|b| self.tabs.contains_key(*b)) else {
                continue;
            };
            if w.active_tab_ids.get(&a.space_id) != a.after.as_ref() {
                continue;
            }
            if w.space_id == a.space_id {
                let before = before.clone();
                self.activate_in(&before, Some(&a.window_id));
            } else if let Some(w) = self.windows.get_mut(&a.window_id) {
                w.active_tab_ids.insert(a.space_id.clone(), before.clone());
            }
        }
        let windows: Vec<String> = self.windows.keys().cloned().collect();
        for wid in windows {
            let tabs = &self.tabs;
            let w = self.windows.get_mut(&wid).expect("listed above");
            w.active_tab_ids.retain(|_, id| tabs.contains_key(id));
            let space = w.space_id.clone();
            if !w.active_tab_ids.contains_key(&space)
                && let Some(shown) = self.tab_to_show(&wid, &space)
            {
                self.activate_in(&shown, Some(&wid));
            }
        }
        self.split_mixed_windows();
        Some(None)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;
    use crate::store::{Clock, CreateWindow, NewTab, TabPatch, resolve_typed};

    fn s(items: &[&str]) -> Vec<String> {
        items.iter().map(|x| (*x).to_owned()).collect()
    }

    #[test]
    fn reverse_order_handles_reordered_anchors_interleaved_runs_and_empty_anchors() {
        // Reordered surviving anchors A2 before A1, plus new tabs x, y, z, and runs before/between/after.
        let current = s(&["x", "A2", "y", "A1", "z"]);
        let before = s(&["m0", "A1", "m1", "m2", "A2", "m3", "m4"]);
        let after = s(&["A1", "A2"]);
        let got = reverse_order(&current, &before, &after, &|_| true);
        assert_eq!(
            got,
            s(&["x", "m1", "m2", "A2", "m3", "m4", "y", "m0", "A1", "z"])
        );

        // No surviving anchors: all missing items prepend in order before new tabs.
        let current = s(&["new1", "new2"]);
        let before = s(&["a", "b", "c"]);
        let after = s(&[]);
        let got = reverse_order(&current, &before, &after, &|_| true);
        assert_eq!(got, s(&["a", "b", "c", "new1", "new2"]));

        // Surviving anchors unchanged relative to `after`: reorder back to `before` order.
        let current = s(&["x", "b", "a", "y"]);
        let before = s(&["a", "b"]);
        let after = s(&["b", "a"]);
        let got = reverse_order(&current, &before, &after, &|_| true);
        assert_eq!(got, s(&["x", "a", "b", "y"]));
    }

    #[test]
    fn batch_200_tab_close_and_interleaved_group_split_folder_undo() {
        let mut b =
            Browser::with_clock(resolve_typed, Clock::Manual(Cell::new(1_760_000_000_000.0)));
        b.update_settings([("newTabPosition".to_owned(), json!("bottom"))]);
        let w = b.create_window(CreateWindow {
            url: Some("https://keep.test".into()),
            ..Default::default()
        });
        let mut ids = b.view_tab_ids(&w, None);
        for i in 0..220usize {
            ids.push(
                b.new_tab(
                    &w,
                    NewTab {
                        url: Some(format!("https://t{i}.test")),
                        background: true,
                        ..Default::default()
                    },
                )
                .unwrap(),
            );
        }
        let split_id = b.create_split(&ids[5..7], "horizontal").unwrap();
        let group_id = b
            .create_group(&ids[10..15], Some("Research"), None, Some("blue".into()))
            .unwrap();
        let folder_id = b
            .new_pinned_folder(&w, &ids[2..4], "Docs", None, None, None)
            .unwrap();

        // Metadata-only rename undo must restore title without disturbing lists/groups/folders/splits.
        let target = ids[20].clone();
        b.record_sidebar_edit(Some(&w), |b| {
            b.update_tab(
                &target,
                TabPatch {
                    custom_title: Some(Some("Custom".into())),
                    ..Default::default()
                },
                None,
            );
        });
        assert!(b.undo_sidebar_edit(&w).is_some());
        assert_eq!(b.tabs[&target].custom_title, None);
        assert!(b.groups.contains_key(&group_id));
        assert!(b.splits.contains_key(&split_id));
        assert!(b.pinned_folders.contains_key(&folder_id));

        // Batch close 205 tabs (including split + group members) and open a new tab before undo.
        let before_order = b.view_tab_ids(&w, None);
        let to_close: Vec<String> = ids[5..210].to_vec();
        b.record_sidebar_edit(Some(&w), |b| {
            b.close_tabs(&to_close);
        });
        assert!(!b.groups.contains_key(&group_id));
        assert!(!b.splits.contains_key(&split_id));
        let later = b
            .new_tab(
                &w,
                NewTab {
                    url: Some("https://later.test".into()),
                    background: true,
                    ..Default::default()
                },
            )
            .unwrap();

        assert!(b.undo_sidebar_edit(&w).is_some());
        let mut expected = before_order;
        expected.push(later.clone());
        assert_eq!(b.view_tab_ids(&w, None), expected);
        assert_eq!(b.splits[&split_id].tab_ids, ids[5..7]);
        assert_eq!(b.groups[&group_id].tab_ids, ids[10..15]);
        assert!(b.tabs.contains_key(&later));
        assert_eq!(
            b.tabs[&ids[10]].wake_adopt_id,
            Some(format!("restore:{}", ids[10]))
        );
        assert!(b.live.contains_key(&ids[10]));
    }
}
