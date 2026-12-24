//! Undo for sidebar edits (store/sidebarUndo.ts): each edit records what it changed in the tabs, lists, groups,
//! folders, spaces, splits and local files, by record, and undo reverses only the fields it changed and no other edit
//! has changed since. Each window has its own stack. The app runs its sidebar edits (closing, moving, pinning,
//! grouping…) through `record_sidebar_edit`; page reports and the automatic clean-up don't go through it.

use std::collections::{HashMap, HashSet};

use indexmap::IndexMap;
use serde_json::{Map, Value, json};

use super::groups::{order_sections, place_block, sync_group_order};
use super::model::{TabList, is_incognito_space};
use super::splits::sanitize_splits;
use super::{Browser, keep_last};
use crate::model::{LocalFilePin, Navigation, PinnedFolder, Space, SplitView, Tab, TabGroup};

const MAX_EDITS: usize = 50;
const RECORDS: [&str; 7] = [
    "tabs",
    "tabLists",
    "groups",
    "pinnedFolders",
    "spaces",
    "splits",
    "localFiles",
];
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

type Records = HashMap<&'static str, IndexMap<String, Value>>;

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

fn values<T: serde::Serialize>(map: &IndexMap<String, T>) -> IndexMap<String, Value> {
    map.iter()
        .map(|(id, r)| (id.clone(), serde_json::to_value(r).unwrap_or(Value::Null)))
        .collect()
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
    let known: HashSet<&String> = before.iter().chain(after).collect();
    let mut out: Vec<String> = current.iter().filter(|id| belongs(id)).cloned().collect();
    let prior: Vec<&String> = before.iter().filter(|id| belongs(id)).collect();
    let comparable: Vec<&String> = out.iter().filter(|id| known.contains(id)).collect();
    let expected: Vec<&String> = after.iter().filter(|id| out.contains(id)).collect();
    if comparable == expected {
        let reordered: Vec<String> = prior
            .iter()
            .filter(|id| out.contains(id))
            .map(|id| (*id).clone())
            .collect();
        let slots: HashSet<&String> = reordered.iter().collect();
        let mut next = reordered.iter();
        for slot in out.iter_mut() {
            if slots.contains(slot)
                && let Some(id) = next.next()
            {
                *slot = id.clone();
            }
        }
    }
    for (at, id) in prior.iter().enumerate() {
        if out.contains(id) {
            continue;
        }
        let next = prior[at + 1..]
            .iter()
            .find(|t| out.contains(t))
            .and_then(|t| out.iter().position(|x| x == *t));
        let prev = prior[..at]
            .iter()
            .rev()
            .find(|t| out.contains(t))
            .and_then(|t| out.iter().position(|x| x == *t))
            .map(|i| i + 1);
        out.insert(next.or(prev).unwrap_or(0), (*id).clone());
    }
    out
}

fn diff_map<T: PartialEq>(
    key: &'static str,
    was: &IndexMap<String, T>,
    now: &IndexMap<String, T>,
    to_val: impl Fn(&T) -> Value,
    changes: &mut Vec<Change>,
) {
    for (id, prev) in was {
        match now.get(id) {
            Some(curr) if prev == curr => {}
            Some(curr) => {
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
            }
            None => {
                changes.push(Change {
                    key,
                    id: id.clone(),
                    before: Some(to_val(prev)),
                    after: None,
                });
            }
        }
    }
    for (id, curr) in now {
        if !was.contains_key(id) {
            changes.push(Change {
                key,
                id: id.clone(),
                before: None,
                after: Some(to_val(curr)),
            });
        }
    }
}

impl Browser {
    fn records(&self) -> Records {
        let mut r: Records = HashMap::new();
        r.insert(
            "tabs",
            self.tabs
                .iter()
                .map(|(id, t)| (id.clone(), tab_value(t)))
                .collect(),
        );
        r.insert(
            "tabLists",
            self.tab_lists
                .iter()
                .map(|(k, ids)| (k.clone(), json!(ids)))
                .collect(),
        );
        r.insert("groups", values(&self.groups));
        r.insert("pinnedFolders", values(&self.pinned_folders));
        r.insert("spaces", values(&self.spaces));
        r.insert("splits", values(&self.splits));
        r.insert("localFiles", values(&self.local_files));
        r
    }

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
        let before_tabs = self.tabs.clone();
        let before_lists = self.tab_lists.clone();
        let before_groups = self.groups.clone();
        let before_folders = self.pinned_folders.clone();
        let before_spaces = self.spaces.clone();
        let before_splits = self.splits.clone();
        let before_files = self.local_files.clone();
        let before_active: Vec<(String, IndexMap<String, String>)> = self
            .windows
            .values()
            .map(|w| (w.id.clone(), w.active_tab_ids.clone()))
            .collect();
        let ids = |b: &Self| -> (HashSet<String>, HashSet<String>, HashSet<String>) {
            (
                b.closed_tabs.iter().map(|c| c.id.clone()).collect(),
                b.cleaned_tabs
                    .iter()
                    .chain(b.private_cleaned_tabs.values().flatten())
                    .map(|c| c.id.clone())
                    .collect(),
                b.closed_groups
                    .iter()
                    .chain(&b.deleted_groups)
                    .map(|c| c.id.clone())
                    .collect(),
            )
        };
        let (closed, cleaned, groups) = ids(self);
        self.undo_depth += 1;
        let result = edit(self);
        self.undo_depth -= 1;
        if !self.windows.contains_key(&window_id) {
            return result;
        }
        let mut changes = Vec::new();
        diff_map("tabs", &before_tabs, &self.tabs, tab_value, &mut changes);
        // Dismissed temporary children have no list entry or independent lifetime to restore.
        changes.retain(|c| !before_tabs.get(&c.id).is_some_and(|t| t.peek_of.is_some()));
        diff_map(
            "tabLists",
            &before_lists,
            &self.tab_lists,
            |ids| json!(ids),
            &mut changes,
        );
        diff_map(
            "groups",
            &before_groups,
            &self.groups,
            |v| serde_json::to_value(v).unwrap_or(Value::Null),
            &mut changes,
        );
        diff_map(
            "pinnedFolders",
            &before_folders,
            &self.pinned_folders,
            |v| serde_json::to_value(v).unwrap_or(Value::Null),
            &mut changes,
        );
        diff_map(
            "spaces",
            &before_spaces,
            &self.spaces,
            |v| serde_json::to_value(v).unwrap_or(Value::Null),
            &mut changes,
        );
        diff_map(
            "splits",
            &before_splits,
            &self.splits,
            |v| serde_json::to_value(v).unwrap_or(Value::Null),
            &mut changes,
        );
        diff_map(
            "localFiles",
            &before_files,
            &self.local_files,
            |v| serde_json::to_value(v).unwrap_or(Value::Null),
            &mut changes,
        );
        let folder_order = (!before_folders.keys().eq(self.pinned_folders.keys())).then(|| {
            (
                before_folders.keys().cloned().collect(),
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
            let mut spaces: Vec<&String> = was.keys().collect();
            spaces.extend(now.active_tab_ids.keys().filter(|k| !was.contains_key(*k)));
            for space in spaces {
                let (b, a) = (was.get(space), now.active_tab_ids.get(space));
                if b != a {
                    active.push(ActiveChange {
                        window_id: wid.clone(),
                        space_id: space.clone(),
                        before: b.cloned(),
                        after: a.cloned(),
                    });
                }
            }
        }
        let (closed_now, cleaned_now, groups_now) = ids(self);
        let added = |was: &HashSet<String>, now: HashSet<String>| -> Vec<String> {
            now.into_iter().filter(|id| !was.contains(id)).collect()
        };
        let entry = SidebarEdit {
            id: self.new_id("undo"),
            changes,
            closed_ids: added(&closed, closed_now),
            cleaned_ids: added(&cleaned, cleaned_now),
            group_ids: added(&groups, groups_now),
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
        let current = self.records();
        let private_spaces: HashSet<String> = self
            .windows
            .values()
            .filter(|w| w.incognito)
            .map(|w| w.space_id.clone())
            .collect();
        let window_private = self.windows[window_id].incognito;
        for key in RECORDS.iter().filter(|k| **k != "tabLists") {
            let mut map = current[key].clone();
            for change in edit.changes.iter().filter(|c| c.key == *key) {
                // A deleted space is never recreated: its native profile may be gone already.
                if *key == "spaces" && !map.contains_key(&change.id) {
                    continue;
                }
                let now = map.get(&change.id).cloned();
                let mut value = reverse_fields(&now, &change.before, &change.after, key);
                let space_of = |v: &Value| {
                    v.get("spaceId")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned()
                };
                if *key == "tabs"
                    && let Some(v) = &value
                {
                    let space = space_of(v);
                    if !self.spaces.contains_key(&space)
                        && !(is_incognito_space(&space) && private_spaces.contains(&space))
                    {
                        continue;
                    }
                }
                if *key == "localFiles"
                    && value
                        .as_ref()
                        .is_some_and(|v| !self.spaces.contains_key(&space_of(v)))
                {
                    continue;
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
                let unloaded_close =
                    *key == "tabs" && loaded_before && unloaded(&change.after) && unloaded(&now);
                if *key == "tabs" && value.is_some() && (now.is_none() || unloaded_close) {
                    let mut v = value.clone().unwrap_or_default();
                    if !self.spaces.contains_key(&space_of(&v)) && !window_private {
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
                }
                match value {
                    Some(v) => {
                        map.insert(change.id.clone(), v);
                    }
                    None => {
                        map.shift_remove(&change.id);
                    }
                }
            }
            self.apply_records(key, map);
        }
        self.prune_pinned_folders();
        if let Some((before, after)) = &edit.folder_order {
            let currently: Vec<String> = current["pinnedFolders"].keys().cloned().collect();
            let folders = self.pinned_folders.clone();
            let order = reverse_order(&currently, before, after, &|id| folders.contains_key(id));
            let mut rest = folders;
            self.pinned_folders = order
                .iter()
                .filter_map(|id| rest.shift_remove(id).map(|f| (id.clone(), f)))
                .collect();
            self.pinned_folders.extend(rest);
        }
        // A newer group assignment wins when undoing a close brings back an older group.
        let mut owners: HashMap<String, String> = HashMap::new();
        for (gid, g) in &current["groups"] {
            for id in g
                .get("tabIds")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                if self
                    .groups
                    .get(gid)
                    .is_some_and(|x| x.tab_ids.iter().any(|t| t == id))
                {
                    owners.insert(id.to_owned(), gid.clone());
                }
            }
        }
        let mut reconciled: IndexMap<String, TabGroup> = IndexMap::new();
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
        let mut tab_lists = self.tab_lists.clone();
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
            let now = tab_lists.get(&c.id).cloned().unwrap_or_default();
            tab_lists.insert(
                c.id.clone(),
                reverse_order(&now, &list(&c.before), &list(&c.after), &belongs),
            );
        }
        for (key, ids) in tab_lists.iter_mut() {
            let mut ordered: Vec<String> = ids
                .iter()
                .filter(|id| {
                    self.tabs
                        .get(*id)
                        .is_some_and(|t| self.tab_list_key(t) == *key)
                })
                .cloned()
                .collect();
            for g in self.groups.values() {
                let members: Vec<String> = ordered
                    .iter()
                    .filter(|id| g.tab_ids.contains(id))
                    .cloned()
                    .collect();
                if !members.is_empty() {
                    ordered = place_block(&ordered, &members, None);
                }
            }
            ordered = order_sections(&ordered, &self.tabs, &self.groups, &self.pinned_folders);
            sync_group_order(
                &mut self.groups,
                &TabList {
                    key: key.clone(),
                    tab_ids: ordered.clone(),
                },
            );
            *ids = ordered;
        }
        tab_lists.retain(|_, ids| !ids.is_empty());
        self.tab_lists = tab_lists;
        for parent in self.peeks.keys().cloned().collect::<Vec<_>>() {
            self.follow_peek_parent(&parent);
        }
        let tabs = &self.tabs;
        self.live.retain(|id, _| tabs.contains_key(id));
        for id in self.tabs.keys() {
            self.live.entry(id.clone()).or_default();
        }
        self.splits = sanitize_splits(&self.splits, &self.tabs);
        let closed: HashSet<&String> = edit.closed_ids.iter().collect();
        let cleaned: HashSet<&String> = edit.cleaned_ids.iter().collect();
        let groups: HashSet<&String> = edit.group_ids.iter().collect();
        self.closed_tabs.retain(|c| !closed.contains(&c.id));
        self.cleaned_tabs.retain(|c| !cleaned.contains(&c.id));
        for list in self.private_cleaned_tabs.values_mut() {
            list.retain(|c| !cleaned.contains(&c.id));
        }
        self.closed_groups.retain(|c| !groups.contains(&c.id));
        self.deleted_groups.retain(|c| !groups.contains(&c.id));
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

    fn apply_records(&mut self, key: &str, map: IndexMap<String, Value>) {
        fn typed<T: serde::de::DeserializeOwned>(
            map: IndexMap<String, Value>,
        ) -> IndexMap<String, T> {
            map.into_iter()
                .filter_map(|(id, v)| serde_json::from_value(v).ok().map(|r| (id, r)))
                .collect()
        }
        match key {
            "tabs" => {
                self.tabs = map
                    .into_iter()
                    .filter_map(|(id, v)| tab_from(&v).map(|t| (id, t)))
                    .collect()
            }
            "groups" => self.groups = typed::<TabGroup>(map),
            "pinnedFolders" => self.pinned_folders = typed::<PinnedFolder>(map),
            "spaces" => self.spaces = typed::<Space>(map),
            "splits" => self.splits = typed::<SplitView>(map),
            "localFiles" => self.local_files = typed::<LocalFilePin>(map),
            _ => {}
        }
    }
}
