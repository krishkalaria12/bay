//! Undo for sidebar edits (store/sidebarUndo.ts): each edit records what it changed in the tabs, lists, groups,
//! folders, spaces, splits and local files, by record, and undo reverses only the fields it changed and no other edit
//! has changed since. Each window has its own stack. The app runs its sidebar edits (closing, moving, pinning,
//! grouping…) through `record_sidebar_edit`; page reports and the automatic clean-up don't go through it.

use std::collections::{HashMap, HashSet};

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::groups::{order_sections, place_block, sync_group_order};
use super::model::{TabList, is_incognito_space};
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

/// A tab serialized with its runtime navigation/adoption fields, which the saved session omits.
#[serde_with::skip_serializing_none]
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TabUndoShadow {
    #[serde(flatten)]
    tab: Tab,
    #[serde(default)]
    navigation: Option<Navigation>,
    #[serde(default)]
    adopt_id: Option<String>,
    #[serde(default)]
    wake_adopt_id: Option<String>,
}

fn tab_value(t: &Tab) -> Value {
    #[serde_with::skip_serializing_none]
    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct ShadowRef<'a> {
        #[serde(flatten)]
        tab: &'a Tab,
        navigation: &'a Option<Navigation>,
        adopt_id: &'a Option<String>,
        wake_adopt_id: &'a Option<String>,
    }
    serde_json::to_value(ShadowRef {
        tab: t,
        navigation: &t.navigation,
        adopt_id: &t.adopt_id,
        wake_adopt_id: &t.wake_adopt_id,
    })
    .unwrap_or(Value::Null)
}

fn tab_from(v: Value) -> Option<Tab> {
    let mut shadow: TabUndoShadow = serde_json::from_value(v).ok()?;
    shadow.tab.navigation = shadow.navigation;
    shadow.tab.adopt_id = shadow.adopt_id;
    shadow.tab.wake_adopt_id = shadow.wake_adopt_id;
    shadow
        .tab
        .extra
        .retain(|k, _| !RUNTIME_TAB_KEYS.contains(&k.as_str()));
    Some(shadow.tab)
}

fn to_json<T: Serialize>(v: &T) -> Value {
    serde_json::to_value(v).unwrap_or(Value::Null)
}

/// A newly added saved row that has only loaded or been focused since is still the same item.
fn same_created_tab(current: Option<&Value>, after: Option<&Value>) -> bool {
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
    current: Option<&Value>,
    before: Option<&Value>,
    after: Option<&Value>,
    key: &str,
) -> Option<Value> {
    if key == "tabs" && before.is_none() && same_created_tab(current, after) {
        return None;
    }
    let (Some(Value::Object(b)), Some(Value::Object(a)), Some(Value::Object(c))) =
        (before, after, current)
    else {
        return if current == after {
            before.cloned()
        } else {
            current.cloned()
        };
    };
    let mut result: Map<String, Value> = c.clone();
    let mut seen = HashSet::new();
    for field in b.keys().chain(a.keys()) {
        if !seen.insert(field) || (key == "tabs" && RUNTIME_TAB_KEYS.contains(&field.as_str())) {
            continue;
        }
        let (was, now) = (b.get(field), a.get(field));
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
    belongs: impl Fn(&str) -> bool,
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
        for slot in &mut out {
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
                let (b, a) = (to_val(prev), to_val(curr));
                if b != a {
                    changes.push(Change {
                        key,
                        id: id.clone(),
                        before: Some(b),
                        after: Some(a),
                    });
                }
            }
            None => changes.push(Change {
                key,
                id: id.clone(),
                before: Some(to_val(prev)),
                after: None,
            }),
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

fn apply_map_changes<T: Serialize + serde::de::DeserializeOwned>(
    map: &mut IndexMap<String, T>,
    changes: &[Change],
    key: &str,
    allow: impl Fn(&IndexMap<String, T>, &Change, Option<&T>) -> bool,
) {
    for change in changes.iter().filter(|c| c.key == key) {
        let now = map.get(&change.id).map(to_json);
        let reversed = reverse_fields(
            now.as_ref(),
            change.before.as_ref(),
            change.after.as_ref(),
            key,
        );
        let next = reversed.and_then(|v| serde_json::from_value::<T>(v).ok());
        if !allow(map, change, next.as_ref()) {
            continue;
        }
        match next {
            Some(record) => {
                map.insert(change.id.clone(), record);
            }
            None => {
                map.shift_remove(&change.id);
            }
        }
    }
}

struct Snapshot {
    tabs: IndexMap<String, Tab>,
    lists: IndexMap<String, Vec<String>>,
    groups: IndexMap<String, TabGroup>,
    folders: IndexMap<String, PinnedFolder>,
    spaces: IndexMap<String, Space>,
    splits: IndexMap<String, SplitView>,
    files: IndexMap<String, LocalFilePin>,
    active: Vec<(String, IndexMap<String, String>)>,
}

impl Browser {
    fn history_ids(&self) -> (HashSet<String>, HashSet<String>, HashSet<String>) {
        (
            self.closed_tabs.iter().map(|c| c.id.clone()).collect(),
            self.cleaned_tabs
                .iter()
                .chain(self.private_cleaned_tabs.values().flatten())
                .map(|c| c.id.clone())
                .collect(),
            self.closed_groups
                .iter()
                .chain(&self.deleted_groups)
                .map(|c| c.id.clone())
                .collect(),
        )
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
        let before = Snapshot {
            tabs: self.tabs.clone(),
            lists: self.tab_lists.clone(),
            groups: self.groups.clone(),
            folders: self.pinned_folders.clone(),
            spaces: self.spaces.clone(),
            splits: self.splits.clone(),
            files: self.local_files.clone(),
            active: self
                .windows
                .values()
                .map(|w| (w.id.clone(), w.active_tab_ids.clone()))
                .collect(),
        };
        let (closed, cleaned, groups) = self.history_ids();
        self.undo_depth += 1;
        let result = edit(self);
        self.undo_depth -= 1;
        if !self.windows.contains_key(&window_id) {
            return result;
        }
        let mut changes = Vec::new();
        diff_map("tabs", &before.tabs, &self.tabs, tab_value, &mut changes);
        diff_map(
            "tabLists",
            &before.lists,
            &self.tab_lists,
            |ids| json!(ids),
            &mut changes,
        );
        diff_map(
            "groups",
            &before.groups,
            &self.groups,
            to_json,
            &mut changes,
        );
        diff_map(
            "pinnedFolders",
            &before.folders,
            &self.pinned_folders,
            to_json,
            &mut changes,
        );
        diff_map(
            "spaces",
            &before.spaces,
            &self.spaces,
            to_json,
            &mut changes,
        );
        diff_map(
            "splits",
            &before.splits,
            &self.splits,
            to_json,
            &mut changes,
        );
        diff_map(
            "localFiles",
            &before.files,
            &self.local_files,
            to_json,
            &mut changes,
        );
        let folder_order = (!before.folders.keys().eq(self.pinned_folders.keys())).then(|| {
            (
                before.folders.keys().cloned().collect(),
                self.pinned_folders.keys().cloned().collect(),
            )
        });
        if changes.is_empty() && folder_order.is_none() {
            return result;
        }
        let mut active = Vec::new();
        for (wid, was) in before.active {
            let Some(now) = self.windows.get(&wid) else {
                continue;
            };
            for space in was
                .keys()
                .chain(now.active_tab_ids.keys().filter(|k| !was.contains_key(*k)))
            {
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
        let (closed_now, cleaned_now, groups_now) = self.history_ids();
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
        let before_folders: Vec<String> = self.pinned_folders.keys().cloned().collect();
        let before_groups: Vec<(String, Vec<String>)> = self
            .groups
            .iter()
            .map(|(gid, g)| (gid.clone(), g.tab_ids.clone()))
            .collect();
        let private_spaces: HashSet<String> = self
            .windows
            .values()
            .filter(|w| w.incognito)
            .map(|w| w.space_id.clone())
            .collect();
        let window_private = self.windows[window_id].incognito;

        // Tabs first (with runtime load/unloaded restoration rules).
        for change in edit.changes.iter().filter(|c| c.key == "tabs") {
            let now = self.tabs.get(&change.id).map(tab_value);
            let value = reverse_fields(
                now.as_ref(),
                change.before.as_ref(),
                change.after.as_ref(),
                "tabs",
            );
            let Some(mut tab) = value.and_then(tab_from) else {
                self.tabs.shift_remove(&change.id);
                continue;
            };
            if !self.spaces.contains_key(&tab.space_id)
                && !(is_incognito_space(&tab.space_id) && private_spaces.contains(&tab.space_id))
            {
                continue;
            }
            let loaded_before = change.before.as_ref().is_some_and(|b| {
                b.get("navigation").is_some_and(|n| !n.is_null()) || b.get("adoptId").is_some()
            });
            let unloaded = |v: Option<&Value>| {
                v.and_then(|v| v.get("unloaded")).and_then(Value::as_bool) == Some(true)
            };
            let unloaded_close =
                loaded_before && unloaded(change.after.as_ref()) && unloaded(now.as_ref());
            if now.is_none() || unloaded_close {
                if !self.spaces.contains_key(&tab.space_id) && !window_private {
                    continue;
                }
                if !self.windows.contains_key(&tab.window_id) {
                    tab.window_id = window_id.to_owned();
                }
                tab.navigation = None;
                tab.adopt_id = None;
                tab.wake_adopt_id = Some(format!("restore:{}", tab.id));
                tab.unloaded = Some(true);
            }
            self.tabs.insert(change.id.clone(), tab);
        }

        // Remaining record maps.
        apply_map_changes(&mut self.groups, &edit.changes, "groups", |_, _, _| true);
        apply_map_changes(
            &mut self.pinned_folders,
            &edit.changes,
            "pinnedFolders",
            |_, _, _| true,
        );
        // A deleted space is never recreated: its native profile may be gone already.
        apply_map_changes(&mut self.spaces, &edit.changes, "spaces", |map, c, _| {
            map.contains_key(&c.id)
        });
        apply_map_changes(&mut self.splits, &edit.changes, "splits", |_, _, _| true);
        let spaces = &self.spaces;
        apply_map_changes(
            &mut self.local_files,
            &edit.changes,
            "localFiles",
            |_, _, next| next.is_none_or(|f| spaces.contains_key(&f.space_id)),
        );

        self.prune_pinned_folders();
        if let Some((before, after)) = &edit.folder_order {
            let mut rest = std::mem::take(&mut self.pinned_folders);
            let order = reverse_order(&before_folders, before, after, |id| rest.contains_key(id));
            self.pinned_folders = order
                .into_iter()
                .filter_map(|id| rest.shift_remove(&id).map(|f| (id, f)))
                .collect();
            self.pinned_folders.extend(rest);
        }
        // A newer group assignment wins when undoing a close brings back an older group.
        let mut owners: HashMap<String, String> = HashMap::new();
        for (gid, tab_ids) in before_groups {
            if let Some(current_group) = self.groups.get(&gid) {
                for id in tab_ids {
                    if current_group.tab_ids.contains(&id) {
                        owners.insert(id, gid.clone());
                    }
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
            let list = |v: Option<&Value>| -> Vec<String> {
                v.and_then(|v| serde_json::from_value(v.clone()).ok())
                    .unwrap_or_default()
            };
            let now = tab_lists.get(&c.id).cloned().unwrap_or_default();
            let reversed = reverse_order(
                &now,
                &list(c.before.as_ref()),
                &list(c.after.as_ref()),
                |id| {
                    self.tabs
                        .get(id)
                        .is_some_and(|t| self.tab_list_key(t) == c.id)
                },
            );
            tab_lists.insert(c.id.clone(), reversed);
        }
        for (key, ids) in &mut tab_lists {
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
        Some(None)
    }
}
