//! Undo for sidebar edits (store/sidebarUndo.ts): each edit records what it changed in the tabs, lists, groups,
//! folders, spaces, splits and local files, by record, and undo reverses only the fields it changed and no other edit
//! has changed since. Each window has its own stack. The app runs its sidebar edits (closing, moving, pinning,
//! grouping…) through `record_sidebar_edit`; page reports and the automatic clean-up don't go through it.

use std::collections::{HashMap, HashSet};

use indexmap::IndexMap;
use serde_json::Value;

use super::groups::{order_sections_in_place, place_block, sync_group_order_ids};
use super::model::is_incognito_space;
use super::splits::sanitize_splits;
use super::tracked_map::{TrackedMap, UndoLog};
use super::{Browser, keep_last};
use crate::model::{
    EnginePick, Extra, LiveItem, LocalFilePin, NewTabHistory, PinnedFolder, Space, SpaceTheme,
    SplitStack, SplitView, Tab, TabGroup,
};
use crate::number::JsNumber;

const MAX_EDITS: usize = 50;
/// What changes as a page loads and is looked at: an undo leaves it be.
const RUNTIME_TAB_KEYS: [&str; 4] = ["navigation", "adoptId", "wakeAdoptId", "lastActiveAt"];

/// Neighbor anchors retained on either side of a removed/moved list span so undo can locate the
/// original position even if several adjacent tabs were closed in later edits.
const LIST_ANCHOR_WINDOW: usize = 8;
/// Cap multi-run removal deltas so degenerate alternating removals fall back to `ListDelta::Full`.
const MAX_REMOVED_RUNS: usize = 16;
/// Lists at or below this length store exact `ListDelta::Full` so every small-list edge case uses
/// full `reverse_order` directly with negligible memory (<2 KB).
const COMPACT_LIST_MIN_LEN: usize = 64;

/// A single non-runtime field diff on a `Tab`. Storing only changed fields avoids cloning untouched
/// large payloads (like 4 KB base64 favicons) or round-tripping through `serde_json::Value`.
#[derive(Clone, Debug, PartialEq)]
pub enum TabFieldChange {
    Id(String, String),
    WindowId(String, String),
    SpaceId(String, String),
    Url(String, String),
    Title(String, String),
    Favicon(Option<String>, Option<String>),
    Pinned(bool, bool),
    Muted(bool, bool),
    Zoom(JsNumber, JsNumber),
    CustomTitle(Option<String>, Option<String>),
    CustomIcon(Option<String>, Option<String>),
    PinnedUrl(Option<String>, Option<String>),
    OpenerId(Option<String>, Option<String>),
    CreatedAt(JsNumber, JsNumber),
    PinnedRow(Option<bool>, Option<bool>),
    FolderId(Option<String>, Option<String>),
    Kept(Option<bool>, Option<bool>),
    LiveItem(Option<LiveItem>, Option<LiveItem>),
    PeekOf(Option<String>, Option<String>),
    Unloaded(Option<bool>, Option<bool>),
    Engine(Option<String>, Option<String>),
    EnginePick(Option<EnginePick>, Option<EnginePick>),
    NewTabHistory(Option<NewTabHistory>, Option<NewTabHistory>),
    FavoriteOrder(Option<u64>, Option<u64>),
    Extra(String, Option<Value>, Option<Value>),
}

/// Typed delta for a single tab in a sidebar edit.
#[derive(Clone, Debug, PartialEq)]
pub enum TabDelta {
    Created(Box<Tab>),
    Deleted {
        before: Box<Tab>,
        loaded_before: bool,
    },
    Modified {
        loaded_before: bool,
        unloaded_after: bool,
        fields: Vec<TabFieldChange>,
    },
}

/// A contiguous run of removed tab IDs with surrounding anchors from the pre-edit list.
#[derive(Clone, Debug, PartialEq)]
pub struct RemovedRun {
    pub items: Vec<String>,
    /// Up to `LIST_ANCHOR_WINDOW` surviving items immediately following this run in `before`.
    pub next_anchors: Vec<String>,
    /// Up to `LIST_ANCHOR_WINDOW` surviving items immediately preceding this run in `before`, closest first.
    pub prev_anchors: Vec<String>,
}

/// Compact delta for a `tab_lists` entry, avoiding O(N) double serialization on every close/move.
#[derive(Clone, Debug, PartialEq)]
pub enum ListDelta {
    /// Pure insertion: every element of `before` stayed in identical relative order in `after`.
    NoOrderChange,
    /// Pure deletion of 1..=`MAX_REMOVED_RUNS` contiguous runs (`after` is a subsequence of `before`).
    Removed { runs: Vec<RemovedRun> },
    /// Contiguous single-tab or block move inside a large list.
    BlockMove {
        block: Vec<String>,
        old_next: Vec<String>,
        old_prev: Vec<String>,
        new_next: Option<String>,
        new_prev: Option<String>,
    },
    /// General fallback for arbitrary permutations or small lists.
    Full {
        before: Vec<String>,
        after: Vec<String>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    Tab {
        id: String,
        delta: TabDelta,
    },
    TabList {
        id: String,
        delta: ListDelta,
    },
    Group {
        id: String,
        before: Option<TabGroup>,
        after: Option<TabGroup>,
    },
    PinnedFolder {
        id: String,
        before: Option<PinnedFolder>,
        after: Option<PinnedFolder>,
    },
    Space {
        id: String,
        before: Option<Space>,
        after: Option<Space>,
    },
    Split {
        id: String,
        before: Option<SplitView>,
        after: Option<SplitView>,
    },
    LocalFile {
        id: String,
        before: Option<LocalFilePin>,
        after: Option<LocalFilePin>,
    },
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

fn tab_was_loaded(t: &Tab) -> bool {
    t.navigation.is_some() || t.adopt_id.is_some()
}

/// A newly added saved row that has only loaded or been focused since is still the same item.
fn same_created_tab(current: &Tab, after: &Tab) -> bool {
    after.pinned_row == Some(true)
        && after.folder_id.is_some()
        && current.id == after.id
        && current.created_at == after.created_at
        && current.space_id == after.space_id
        && current.pinned == after.pinned
        && current.pinned_row == after.pinned_row
        && current.folder_id == after.folder_id
        && current.pinned_url == after.pinned_url
        && current.custom_title == after.custom_title
        && current.custom_icon == after.custom_icon
        && current.kept == after.kept
}

fn diff_tab_fields(before: &Tab, after: &Tab) -> Vec<TabFieldChange> {
    let mut fields = Vec::new();
    macro_rules! check {
        ($field:ident, $variant:ident) => {
            if before.$field != after.$field {
                fields.push(TabFieldChange::$variant(
                    before.$field.clone(),
                    after.$field.clone(),
                ));
            }
        };
    }
    check!(id, Id);
    check!(window_id, WindowId);
    check!(space_id, SpaceId);
    check!(url, Url);
    check!(title, Title);
    check!(favicon, Favicon);
    check!(pinned, Pinned);
    check!(muted, Muted);
    check!(zoom, Zoom);
    check!(custom_title, CustomTitle);
    check!(custom_icon, CustomIcon);
    check!(pinned_url, PinnedUrl);
    check!(opener_id, OpenerId);
    check!(created_at, CreatedAt);
    check!(pinned_row, PinnedRow);
    check!(folder_id, FolderId);
    check!(kept, Kept);
    check!(live_item, LiveItem);
    check!(peek_of, PeekOf);
    check!(unloaded, Unloaded);
    check!(engine, Engine);
    check!(engine_pick, EnginePick);
    check!(new_tab_history, NewTabHistory);
    check!(favorite_order, FavoriteOrder);
    if before.extra != after.extra {
        for (k, b_val) in &before.extra {
            if RUNTIME_TAB_KEYS.contains(&k.as_str()) {
                continue;
            }
            let a_val = after.extra.get(k);
            if Some(b_val) != a_val {
                fields.push(TabFieldChange::Extra(
                    k.clone(),
                    Some(b_val.clone()),
                    a_val.cloned(),
                ));
            }
        }
        for (k, a_val) in &after.extra {
            if RUNTIME_TAB_KEYS.contains(&k.as_str()) || before.extra.contains_key(k) {
                continue;
            }
            fields.push(TabFieldChange::Extra(k.clone(), None, Some(a_val.clone())));
        }
    }
    fields
}

fn target_space_after_tab_reversal<'a>(current: &'a Tab, fields: &'a [TabFieldChange]) -> &'a str {
    for f in fields {
        if let TabFieldChange::SpaceId(before, after) = f {
            return if current.space_id == *after {
                before.as_str()
            } else {
                current.space_id.as_str()
            };
        }
    }
    current.space_id.as_str()
}

fn apply_tab_field_reversals(tab: &mut Tab, fields: &[TabFieldChange]) -> bool {
    let mut changed = false;
    macro_rules! revert {
        ($target:expr, $before:expr, $after:expr) => {
            if $target == *$after {
                $target = $before.clone();
                changed = true;
            }
        };
    }
    for f in fields {
        match f {
            TabFieldChange::Id(b, a) => revert!(tab.id, b, a),
            TabFieldChange::WindowId(b, a) => revert!(tab.window_id, b, a),
            TabFieldChange::SpaceId(b, a) => revert!(tab.space_id, b, a),
            TabFieldChange::Url(b, a) => revert!(tab.url, b, a),
            TabFieldChange::Title(b, a) => revert!(tab.title, b, a),
            TabFieldChange::Favicon(b, a) => revert!(tab.favicon, b, a),
            TabFieldChange::Pinned(b, a) => revert!(tab.pinned, b, a),
            TabFieldChange::Muted(b, a) => revert!(tab.muted, b, a),
            TabFieldChange::Zoom(b, a) => revert!(tab.zoom, b, a),
            TabFieldChange::CustomTitle(b, a) => revert!(tab.custom_title, b, a),
            TabFieldChange::CustomIcon(b, a) => revert!(tab.custom_icon, b, a),
            TabFieldChange::PinnedUrl(b, a) => revert!(tab.pinned_url, b, a),
            TabFieldChange::OpenerId(b, a) => revert!(tab.opener_id, b, a),
            TabFieldChange::CreatedAt(b, a) => revert!(tab.created_at, b, a),
            TabFieldChange::PinnedRow(b, a) => revert!(tab.pinned_row, b, a),
            TabFieldChange::FolderId(b, a) => revert!(tab.folder_id, b, a),
            TabFieldChange::Kept(b, a) => revert!(tab.kept, b, a),
            TabFieldChange::LiveItem(b, a) => revert!(tab.live_item, b, a),
            TabFieldChange::PeekOf(b, a) => revert!(tab.peek_of, b, a),
            TabFieldChange::Unloaded(b, a) => revert!(tab.unloaded, b, a),
            TabFieldChange::Engine(b, a) => revert!(tab.engine, b, a),
            TabFieldChange::EnginePick(b, a) => revert!(tab.engine_pick, b, a),
            TabFieldChange::NewTabHistory(b, a) => revert!(tab.new_tab_history, b, a),
            TabFieldChange::FavoriteOrder(b, a) => revert!(tab.favorite_order, b, a),
            TabFieldChange::Extra(k, b, a) => {
                if tab.extra.get(k) == a.as_ref() {
                    match b {
                        Some(v) => {
                            tab.extra.insert(k.clone(), v.clone());
                        }
                        None => {
                            tab.extra.shift_remove(k);
                        }
                    }
                    changed = true;
                }
            }
        }
    }
    changed
}

fn reverse_extra(current: &mut Extra, before: &Extra, after: &Extra) -> bool {
    if before == after {
        return false;
    }
    let mut changed = false;
    for (k, b_val) in before {
        let a_val = after.get(k);
        if Some(b_val) != a_val && current.get(k) == a_val {
            current.insert(k.clone(), b_val.clone());
            changed = true;
        }
    }
    for (k, a_val) in after {
        if !before.contains_key(k) && current.get(k) == Some(a_val) {
            current.shift_remove(k);
            changed = true;
        }
    }
    changed
}

macro_rules! reverse_field {
    ($cur:expr, $bef:expr, $aft:expr, $field:ident, $changed:expr) => {
        if $bef.$field != $aft.$field && $cur.$field == $aft.$field {
            $cur.$field = $bef.$field.clone();
            $changed = true;
        }
    };
}

trait ReversibleRecord: Clone + PartialEq {
    fn reverse_fields_in_place(&mut self, before: &Self, after: &Self) -> bool;
}

impl ReversibleRecord for TabGroup {
    fn reverse_fields_in_place(&mut self, before: &Self, after: &Self) -> bool {
        let mut changed = false;
        reverse_field!(self, before, after, id, changed);
        reverse_field!(self, before, after, space_id, changed);
        reverse_field!(self, before, after, name, changed);
        reverse_field!(self, before, after, icon, changed);
        reverse_field!(self, before, after, color, changed);
        reverse_field!(self, before, after, collapsed, changed);
        reverse_field!(self, before, after, pinned, changed);
        reverse_field!(self, before, after, tab_ids, changed);
        reverse_field!(self, before, after, created_at, changed);
        reverse_field!(self, before, after, auto_ungroup, changed);
        reverse_field!(self, before, after, pinned_opener_id, changed);
        changed |= reverse_extra(&mut self.extra, &before.extra, &after.extra);
        changed
    }
}

impl ReversibleRecord for PinnedFolder {
    fn reverse_fields_in_place(&mut self, before: &Self, after: &Self) -> bool {
        let mut changed = false;
        reverse_field!(self, before, after, id, changed);
        reverse_field!(self, before, after, parent_id, changed);
        reverse_field!(self, before, after, before_id, changed);
        reverse_field!(self, before, after, space_id, changed);
        reverse_field!(self, before, after, name, changed);
        reverse_field!(self, before, after, icon, changed);
        reverse_field!(self, before, after, collapsed, changed);
        reverse_field!(self, before, after, created_at, changed);
        changed |= reverse_extra(&mut self.extra, &before.extra, &after.extra);
        changed
    }
}

impl ReversibleRecord for Space {
    fn reverse_fields_in_place(&mut self, before: &Self, after: &Self) -> bool {
        let mut changed = false;
        reverse_field!(self, before, after, id, changed);
        reverse_field!(self, before, after, name, changed);
        reverse_field!(self, before, after, color, changed);
        reverse_field!(self, before, after, icon, changed);
        reverse_field!(self, before, after, created_at, changed);
        reverse_field!(self, before, after, profile_id, changed);
        reverse_field!(self, before, after, shares_sign_ins, changed);
        let _: &Option<Option<SpaceTheme>> = &self.theme;
        reverse_field!(self, before, after, theme, changed);
        reverse_field!(self, before, after, follow_site, changed);
        reverse_field!(self, before, after, clean_up_after_hours, changed);
        reverse_field!(self, before, after, folded, changed);
        changed |= reverse_extra(&mut self.extra, &before.extra, &after.extra);
        changed
    }
}

impl ReversibleRecord for SplitView {
    fn reverse_fields_in_place(&mut self, before: &Self, after: &Self) -> bool {
        let mut changed = false;
        reverse_field!(self, before, after, id, changed);
        reverse_field!(self, before, after, tab_ids, changed);
        reverse_field!(self, before, after, orientation, changed);
        reverse_field!(self, before, after, sizes, changed);
        let _: &Vec<SplitStack> = &self.stacks;
        reverse_field!(self, before, after, stacks, changed);
        changed |= reverse_extra(&mut self.extra, &before.extra, &after.extra);
        changed
    }
}

impl ReversibleRecord for LocalFilePin {
    fn reverse_fields_in_place(&mut self, before: &Self, after: &Self) -> bool {
        let mut changed = false;
        reverse_field!(self, before, after, id, changed);
        reverse_field!(self, before, after, space_id, changed);
        reverse_field!(self, before, after, path, changed);
        reverse_field!(self, before, after, name, changed);
        reverse_field!(self, before, after, kind, changed);
        reverse_field!(self, before, after, created_at, changed);
        reverse_field!(self, before, after, order, changed);
        reverse_field!(self, before, after, expanded, changed);
        changed |= reverse_extra(&mut self.extra, &before.extra, &after.extra);
        changed
    }
}

fn apply_record_change<T: ReversibleRecord>(
    map: &mut TrackedMap<T>,
    id: &str,
    before: &Option<T>,
    after: &Option<T>,
    guard: impl Fn(&T) -> bool,
) {
    match (before, after) {
        (Some(b), Some(a)) => {
            let Some(cur) = map.get(id) else {
                return;
            };
            let mut next = cur.clone();
            if next.reverse_fields_in_place(b, a) && guard(&next) {
                map.set(id.to_owned(), next);
            }
        }
        (Some(b), None) => {
            if !map.contains_key(id) && guard(b) {
                map.set(id.to_owned(), b.clone());
            }
        }
        (None, Some(a)) => {
            if map.get(id) == Some(a) {
                map.remove_discard(id);
            }
        }
        (None, None) => {}
    }
}

impl ListDelta {
    fn diff(before: &[String], after: &[String]) -> Option<Self> {
        let common_prefix = before
            .iter()
            .zip(after.iter())
            .take_while(|(a, b)| a == b)
            .count();
        let rem_before = before.len() - common_prefix;
        let rem_after = after.len() - common_prefix;
        let common_suffix = before[common_prefix..]
            .iter()
            .rev()
            .zip(after[common_prefix..].iter().rev())
            .take(rem_before.min(rem_after))
            .take_while(|(a, b)| a == b)
            .count();
        let b_end = before.len() - common_suffix;
        let a_end = after.len() - common_suffix;
        if common_prefix == b_end && common_prefix == a_end {
            return None;
        }
        let b_mid = &before[common_prefix..b_end];
        let a_mid = &after[common_prefix..a_end];

        // Pure contiguous insertion: `before` elements kept exact order and none were removed.
        if b_mid.is_empty() {
            return Some(Self::NoOrderChange);
        }

        if before.len() > COMPACT_LIST_MIN_LEN {
            // Pure contiguous deletion (e.g. `close_tab`, contiguous `close_tabs`).
            if a_mid.is_empty() {
                let next_anchors = before[b_end..]
                    .iter()
                    .take(LIST_ANCHOR_WINDOW)
                    .cloned()
                    .collect();
                let prev_anchors = before[..common_prefix]
                    .iter()
                    .rev()
                    .take(LIST_ANCHOR_WINDOW)
                    .cloned()
                    .collect();
                return Some(Self::Removed {
                    runs: vec![RemovedRun {
                        items: b_mid.to_vec(),
                        next_anchors,
                        prev_anchors,
                    }],
                });
            }

            // Pure multi-run deletion (e.g. `clean_up_tabs`, scattered `close_tabs`).
            if a_mid.len() < b_mid.len() {
                let mut runs: Vec<RemovedRun> = Vec::new();
                let mut bi = 0usize;
                let mut ai = 0usize;
                while bi < b_mid.len() {
                    if ai < a_mid.len() && b_mid[bi] == a_mid[ai] {
                        bi += 1;
                        ai += 1;
                    } else {
                        let run_start = bi;
                        while bi < b_mid.len() && (ai >= a_mid.len() || b_mid[bi] != a_mid[ai]) {
                            bi += 1;
                        }
                        if runs.len() == MAX_REMOVED_RUNS {
                            runs.clear();
                            ai = usize::MAX;
                            break;
                        }
                        let anchor_at = common_prefix + ai;
                        let next_anchors = after[anchor_at..]
                            .iter()
                            .take(LIST_ANCHOR_WINDOW)
                            .cloned()
                            .collect();
                        let prev_anchors = after[..anchor_at]
                            .iter()
                            .rev()
                            .take(LIST_ANCHOR_WINDOW)
                            .cloned()
                            .collect();
                        runs.push(RemovedRun {
                            items: b_mid[run_start..bi].to_vec(),
                            next_anchors,
                            prev_anchors,
                        });
                    }
                }
                if ai == a_mid.len() && !runs.is_empty() {
                    return Some(Self::Removed { runs });
                }
            }

            // Contiguous single-tab or block move (cyclic rotation of the differing middle slice).
            if b_mid.len() == a_mid.len() && b_mid.len() >= 2 {
                let m = b_mid.len();
                if let Some(r) = a_mid.iter().position(|x| x == &b_mid[0])
                    && r > 0
                    && r < m
                    && b_mid[..m - r] == a_mid[r..]
                    && b_mid[m - r..] == a_mid[..r]
                {
                    let k = m - r;
                    if k <= r {
                        // `b_mid[..k]` moved forward past `b_mid[k..]`.
                        return Some(Self::BlockMove {
                            block: b_mid[..k].to_vec(),
                            old_next: before[common_prefix + k..]
                                .iter()
                                .take(LIST_ANCHOR_WINDOW)
                                .cloned()
                                .collect(),
                            old_prev: before[..common_prefix]
                                .iter()
                                .rev()
                                .take(LIST_ANCHOR_WINDOW)
                                .cloned()
                                .collect(),
                            new_prev: Some(after[common_prefix + r - 1].clone()),
                            new_next: after.get(a_end).cloned(),
                        });
                    }
                    // `b_mid[k..]` (len `r`) moved backward ahead of `b_mid[..k]`.
                    return Some(Self::BlockMove {
                        block: b_mid[k..].to_vec(),
                        old_next: before[b_end..]
                            .iter()
                            .take(LIST_ANCHOR_WINDOW)
                            .cloned()
                            .collect(),
                        old_prev: before[..common_prefix + k]
                            .iter()
                            .rev()
                            .take(LIST_ANCHOR_WINDOW)
                            .cloned()
                            .collect(),
                        new_prev: common_prefix.checked_sub(1).map(|i| after[i].clone()),
                        new_next: Some(after[common_prefix + r].clone()),
                    });
                }
            }
        }

        Some(Self::Full {
            before: before.to_vec(),
            after: after.to_vec(),
        })
    }

    fn apply_in_place(
        &self,
        list: &mut Vec<String>,
        filter_existing: bool,
        belongs: &dyn Fn(&str) -> bool,
    ) {
        if filter_existing {
            list.retain(|id| belongs(id));
        }
        match self {
            Self::NoOrderChange => {}
            Self::Removed { runs } => {
                let total_items: usize = runs.iter().map(|r| r.items.len()).sum();
                if runs.len() == 1 && total_items == 1 {
                    let run = &runs[0];
                    let item = &run.items[0];
                    if belongs(item) && !list.iter().any(|x| x == item) {
                        let idx = find_anchor_index(list, &run.next_anchors, &run.prev_anchors);
                        list.insert(idx, item.clone());
                    }
                    return;
                }
                let mut present: HashSet<String> = list.iter().cloned().collect();
                for run in runs {
                    let missing: Vec<String> = run
                        .items
                        .iter()
                        .filter(|id| belongs(id) && present.insert((*id).clone()))
                        .cloned()
                        .collect();
                    if missing.is_empty() {
                        continue;
                    }
                    let idx = find_anchor_index(list, &run.next_anchors, &run.prev_anchors);
                    list.splice(idx..idx, missing);
                }
            }
            Self::BlockMove {
                block,
                old_next,
                old_prev,
                new_next,
                new_prev,
            } => {
                if block.len() == 1 {
                    let target = &block[0];
                    let mut target_pos = None;
                    let mut new_prev_pos = None;
                    let mut new_next_pos = None;
                    for (i, id) in list.iter().enumerate() {
                        if id == target {
                            target_pos = Some(i);
                        } else if new_prev.as_deref() == Some(id.as_str()) {
                            new_prev_pos = Some(i);
                        } else if new_next.as_deref() == Some(id.as_str()) {
                            new_next_pos = Some(i);
                        }
                    }
                    let Some(pos) = target_pos else {
                        return;
                    };
                    if new_prev_pos.is_some_and(|p| pos <= p)
                        || new_next_pos.is_some_and(|n| pos >= n)
                    {
                        return;
                    }
                    let item = list.remove(pos);
                    let idx = find_anchor_index(list, old_next, old_prev);
                    list.insert(idx, item);
                    return;
                }
                let block_set: HashSet<&str> = block.iter().map(String::as_str).collect();
                let mut found: Vec<(usize, &str)> = Vec::with_capacity(block.len());
                let mut new_prev_pos = None;
                let mut new_next_pos = None;
                for (i, id) in list.iter().enumerate() {
                    if block_set.contains(id.as_str()) {
                        found.push((i, id.as_str()));
                    } else if new_prev.as_deref() == Some(id.as_str()) {
                        new_prev_pos = Some(i);
                    } else if new_next.as_deref() == Some(id.as_str()) {
                        new_next_pos = Some(i);
                    }
                }
                if found.is_empty() {
                    return;
                }
                let first_pos = found[0].0;
                let last_pos = found[found.len() - 1].0;
                if new_prev_pos.is_some_and(|p| first_pos <= p)
                    || new_next_pos.is_some_and(|n| last_pos >= n)
                {
                    return;
                }
                let expected_order = block
                    .iter()
                    .map(String::as_str)
                    .filter(|id| found.iter().any(|(_, fid)| fid == id));
                if !found.iter().map(|(_, fid)| *fid).eq(expected_order) {
                    return;
                }
                let extracted: Vec<String> = found.iter().map(|(_, id)| (*id).to_owned()).collect();
                list.retain(|id| !block_set.contains(id.as_str()));
                let idx = find_anchor_index(list, old_next, old_prev);
                list.splice(idx..idx, extracted);
            }
            Self::Full { before, after } => {
                *list = reverse_order(list, before, after, belongs);
            }
        }
    }
}

fn find_anchor_index(list: &[String], next_anchors: &[String], prev_anchors: &[String]) -> usize {
    for anchor in next_anchors {
        if let Some(pos) = list.iter().position(|id| id == anchor) {
            return pos;
        }
    }
    for anchor in prev_anchors {
        if let Some(pos) = list.iter().position(|id| id == anchor) {
            return pos + 1;
        }
    }
    0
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

/// 128-bit fingerprint of an ID string for allocation-free change detection on bounded ID lists
/// (`closed_tabs`, `closed_groups`, `deleted_groups`).
#[inline]
fn hash_id_128(id: &str) -> [u64; 2] {
    let mut h1: u64 = 0xcbf2_9ce4_8422_2325;
    let mut h2: u64 = 0x8422_2325_cbf2_9ce4 ^ (id.len() as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    for &b in id.as_bytes() {
        h1 ^= u64::from(b);
        h1 = h1.wrapping_mul(0x0000_0100_0000_01b3);
        h2 = h2.wrapping_mul(0x0000_0100_0000_01b3) ^ u64::from(b).wrapping_mul(0x517c_c1b7);
    }
    [h1, h2]
}

const SMALL_ID_CAP: usize = 64;

struct IdSnapshot {
    len: usize,
    inline: [[u64; 2]; SMALL_ID_CAP],
    overflow: Vec<[u64; 2]>,
}

impl IdSnapshot {
    fn empty() -> Self {
        Self {
            len: 0,
            inline: [[0u64; 2]; SMALL_ID_CAP],
            overflow: Vec::new(),
        }
    }

    fn capture<'a>(iter: impl Iterator<Item = &'a str>) -> Self {
        let mut snap = Self::empty();
        for id in iter {
            let h = hash_id_128(id);
            if !snap.overflow.is_empty() {
                snap.overflow.push(h);
            } else if snap.len < SMALL_ID_CAP {
                snap.inline[snap.len] = h;
                snap.len += 1;
            } else {
                snap.overflow.reserve(SMALL_ID_CAP * 2);
                snap.overflow.extend_from_slice(&snap.inline);
                snap.overflow.push(h);
            }
        }
        snap
    }

    fn as_slice(&self) -> &[[u64; 2]] {
        if !self.overflow.is_empty() {
            self.overflow.as_slice()
        } else {
            &self.inline[..self.len]
        }
    }

    fn diff_added<'a>(&self, after: impl Iterator<Item = &'a str> + Clone) -> Vec<String> {
        let before = self.as_slice();
        if before.is_empty() {
            let mut seen = HashSet::new();
            return after
                .filter(|id| seen.insert(*id))
                .map(str::to_owned)
                .collect();
        }
        // Fast path: unchanged sequence (zero allocations).
        let mut same = true;
        let mut count = 0usize;
        for id in after.clone() {
            if count >= before.len() || hash_id_128(id) != before[count] {
                same = false;
                break;
            }
            count += 1;
        }
        if same && count == before.len() {
            return Vec::new();
        }
        let mut seen = HashSet::new();
        if before.len() <= 32 {
            after
                .filter(|id| {
                    let h = hash_id_128(id);
                    !before.contains(&h) && seen.insert(*id)
                })
                .map(str::to_owned)
                .collect()
        } else {
            let was: HashSet<[u64; 2]> = before.iter().copied().collect();
            after
                .filter(|id| !was.contains(&hash_id_128(id)) && seen.insert(*id))
                .map(str::to_owned)
                .collect()
        }
    }
}

fn diff_added_ids<'a>(
    before: &[String],
    after: impl Iterator<Item = &'a str> + Clone,
) -> Vec<String> {
    if after.clone().eq(before.iter().map(String::as_str)) {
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

fn diff_tab_log(log: UndoLog<Tab>, now: &TrackedMap<Tab>, changes: &mut Vec<Change>) {
    if let Some(was) = log.full_snapshot {
        let mut matched = 0usize;
        for (i, (id, prev)) in was.iter().enumerate() {
            let curr = match now.get_index(i) {
                Some((now_id, curr)) if now_id == id => Some(curr),
                _ => now.get(id),
            };
            if let Some(curr) = curr {
                matched += 1;
                if prev == curr || prev.peek_of.is_some() {
                    continue;
                }
                let fields = diff_tab_fields(prev, curr);
                let loaded_before = tab_was_loaded(prev);
                let unloaded_after = curr.unloaded == Some(true);
                if !fields.is_empty() || (loaded_before && unloaded_after) {
                    changes.push(Change::Tab {
                        id: id.clone(),
                        delta: TabDelta::Modified {
                            loaded_before,
                            unloaded_after,
                            fields,
                        },
                    });
                }
            } else if prev.peek_of.is_none() {
                changes.push(Change::Tab {
                    id: id.clone(),
                    delta: TabDelta::Deleted {
                        loaded_before: tab_was_loaded(prev),
                        before: Box::new(prev.clone()),
                    },
                });
            }
        }
        if matched < now.len() {
            let was_keys: HashSet<&str> = was.iter().map(|(k, _)| k.as_str()).collect();
            for (id, curr) in now {
                if !was_keys.contains(id.as_str()) {
                    changes.push(Change::Tab {
                        id: id.clone(),
                        delta: TabDelta::Created(Box::new(curr.clone())),
                    });
                }
            }
        }
        return;
    }

    for (id, before) in log.before {
        let curr = now.get(&id);
        match (before, curr) {
            (Some(prev), Some(curr)) => {
                if prev == *curr || prev.peek_of.is_some() {
                    continue;
                }
                let fields = diff_tab_fields(&prev, curr);
                let loaded_before = tab_was_loaded(&prev);
                let unloaded_after = curr.unloaded == Some(true);
                if !fields.is_empty() || (loaded_before && unloaded_after) {
                    changes.push(Change::Tab {
                        id,
                        delta: TabDelta::Modified {
                            loaded_before,
                            unloaded_after,
                            fields,
                        },
                    });
                }
            }
            (Some(prev), None) => {
                if prev.peek_of.is_none() {
                    let loaded_before = tab_was_loaded(&prev);
                    changes.push(Change::Tab {
                        id,
                        delta: TabDelta::Deleted {
                            before: Box::new(prev),
                            loaded_before,
                        },
                    });
                }
            }
            (None, Some(curr)) => {
                changes.push(Change::Tab {
                    id,
                    delta: TabDelta::Created(Box::new(curr.clone())),
                });
            }
            (None, None) => {}
        }
    }
}

fn diff_list_log(
    log: UndoLog<Vec<String>>,
    now: &TrackedMap<Vec<String>>,
    changes: &mut Vec<Change>,
) {
    if let Some(was) = log.full_snapshot {
        let mut matched = 0usize;
        for (i, (id, prev)) in was.iter().enumerate() {
            let curr = match now.get_index(i) {
                Some((now_id, curr)) if now_id == id => Some(curr),
                _ => now.get(id),
            };
            if let Some(curr) = curr {
                matched += 1;
                if let Some(delta) = ListDelta::diff(prev, curr) {
                    changes.push(Change::TabList {
                        id: id.clone(),
                        delta,
                    });
                }
            } else if let Some(delta) = ListDelta::diff(prev, &[]) {
                changes.push(Change::TabList {
                    id: id.clone(),
                    delta,
                });
            }
        }
        if matched < now.len() {
            let was_keys: HashSet<&str> = was.iter().map(|(k, _)| k.as_str()).collect();
            for (id, curr) in now {
                if !was_keys.contains(id.as_str())
                    && let Some(delta) = ListDelta::diff(&[], curr)
                {
                    changes.push(Change::TabList {
                        id: id.clone(),
                        delta,
                    });
                }
            }
        }
        return;
    }

    for (id, before) in log.before {
        let before_slice = before.as_deref().unwrap_or(&[]);
        let after_slice = now.get(&id).map_or(&[][..], Vec::as_slice);
        if let Some(delta) = ListDelta::diff(before_slice, after_slice) {
            changes.push(Change::TabList { id, delta });
        }
    }
}

fn diff_record_log<T: Clone + PartialEq>(
    log: UndoLog<T>,
    now: &TrackedMap<T>,
    changes: &mut Vec<Change>,
    make: impl Fn(String, Option<T>, Option<T>) -> Change,
) {
    if let Some(was) = log.full_snapshot {
        let mut matched = 0usize;
        for (i, (id, prev)) in was.iter().enumerate() {
            let curr = match now.get_index(i) {
                Some((now_id, curr)) if now_id == id => Some(curr),
                _ => now.get(id),
            };
            if let Some(curr) = curr {
                matched += 1;
                if prev != curr {
                    changes.push(make(id.clone(), Some(prev.clone()), Some(curr.clone())));
                }
            } else {
                changes.push(make(id.clone(), Some(prev.clone()), None));
            }
        }
        if matched < now.len() {
            let was_keys: HashSet<&str> = was.iter().map(|(k, _)| k.as_str()).collect();
            for (id, curr) in now {
                if !was_keys.contains(id.as_str()) {
                    changes.push(make(id.clone(), None, Some(curr.clone())));
                }
            }
        }
        return;
    }

    for (id, before) in log.before {
        let curr = now.get(&id);
        match (before, curr) {
            (Some(prev), Some(curr)) => {
                if prev != *curr {
                    changes.push(make(id, Some(prev), Some(curr.clone())));
                }
            }
            (Some(prev), None) => {
                changes.push(make(id, Some(prev), None));
            }
            (None, Some(curr)) => {
                changes.push(make(id, None, Some(curr.clone())));
            }
            (None, None) => {}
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

        // Start lazy journaled recording across all 7 maps + archive: O(1), zero clones!
        self.tabs.start_recording(false);
        self.tab_lists.start_recording(false);
        self.groups.start_recording(false);
        self.pinned_folders.start_recording(true);
        self.spaces.start_recording(false);
        self.splits.start_recording(false);
        self.local_files.start_recording(false);
        self.cleaned_tabs.start_recording();

        let before_active: Vec<(String, Vec<(String, String)>)> = self
            .windows
            .values()
            .map(|w| {
                (
                    w.id.clone(),
                    w.active_tab_ids
                        .iter()
                        .map(|(s, t)| (s.clone(), t.clone()))
                        .collect(),
                )
            })
            .collect();
        let before_closed = IdSnapshot::capture(self.closed_tabs.iter().map(|c| c.id.as_str()));
        let before_private_cleaned = if self.private_cleaned_tabs.is_empty() {
            IdSnapshot::empty()
        } else {
            IdSnapshot::capture(
                self.private_cleaned_tabs
                    .values()
                    .flatten()
                    .map(|c| c.id.as_str()),
            )
        };
        let before_group_ids = IdSnapshot::capture(
            self.closed_groups
                .iter()
                .chain(&self.deleted_groups)
                .map(|c| c.id.as_str()),
        );

        self.undo_depth += 1;
        let result = edit(self);
        self.undo_depth -= 1;

        // Always finish recording unconditionally so no map can ever leak an active log.
        let tabs_log = self.tabs.finish_recording();
        let lists_log = self.tab_lists.finish_recording();
        let groups_log = self.groups.finish_recording();
        let folders_log = self.pinned_folders.finish_recording();
        let spaces_log = self.spaces.finish_recording();
        let splits_log = self.splits.finish_recording();
        let files_log = self.local_files.finish_recording();
        let cleaned_before = self.cleaned_tabs.finish_recording();

        if !self.windows.contains_key(&window_id) {
            return result;
        }

        let mut changes = Vec::new();
        if let Some(log) = tabs_log
            && !log.is_empty()
        {
            diff_tab_log(log, &self.tabs, &mut changes);
        }
        if let Some(log) = lists_log
            && !log.is_empty()
        {
            diff_list_log(log, &self.tab_lists, &mut changes);
        }
        if let Some(log) = groups_log
            && !log.is_empty()
        {
            diff_record_log(log, &self.groups, &mut changes, |id, before, after| {
                Change::Group { id, before, after }
            });
        }
        let mut folder_order = None;
        if let Some(mut log) = folders_log
            && !log.is_empty()
        {
            if let Some(before_order) = log.order_snapshot.take()
                && !before_order.iter().eq(self.pinned_folders.keys())
            {
                folder_order = Some((before_order, self.pinned_folders.keys().cloned().collect()));
            }
            diff_record_log(
                log,
                &self.pinned_folders,
                &mut changes,
                |id, before, after| Change::PinnedFolder { id, before, after },
            );
        }
        if let Some(log) = spaces_log
            && !log.is_empty()
        {
            diff_record_log(log, &self.spaces, &mut changes, |id, before, after| {
                Change::Space { id, before, after }
            });
        }
        if let Some(log) = splits_log
            && !log.is_empty()
        {
            diff_record_log(log, &self.splits, &mut changes, |id, before, after| {
                Change::Split { id, before, after }
            });
        }
        if let Some(log) = files_log
            && !log.is_empty()
        {
            diff_record_log(log, &self.local_files, &mut changes, |id, before, after| {
                Change::LocalFile { id, before, after }
            });
        }

        if changes.is_empty() && folder_order.is_none() {
            return result;
        }

        let mut active = Vec::new();
        for (wid, was) in before_active {
            let Some(now) = self.windows.get(&wid) else {
                continue;
            };
            if was.len() == now.active_tab_ids.len()
                && was
                    .iter()
                    .all(|(space, b)| now.active_tab_ids.get(space) == Some(b))
            {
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
                if !was.iter().any(|(s, _)| s == space) {
                    active.push(ActiveChange {
                        window_id: wid.clone(),
                        space_id: space.clone(),
                        before: None,
                        after: Some(a.clone()),
                    });
                }
            }
        }

        let closed_ids = before_closed.diff_added(self.closed_tabs.iter().map(|c| c.id.as_str()));
        let mut cleaned_ids = if let Some(before) = cleaned_before {
            diff_added_ids(&before, self.cleaned_tabs.iter().map(|c| c.id.as_str()))
        } else {
            Vec::new()
        };
        if !self.private_cleaned_tabs.is_empty() {
            let priv_added = before_private_cleaned.diff_added(
                self.private_cleaned_tabs
                    .values()
                    .flatten()
                    .map(|c| c.id.as_str()),
            );
            if cleaned_ids.is_empty() {
                cleaned_ids = priv_added;
            } else {
                for id in priv_added {
                    if !cleaned_ids.contains(&id) {
                        cleaned_ids.push(id);
                    }
                }
            }
        }
        let group_ids = before_group_ids.diff_added(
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
            match c {
                Change::Tab { .. } => has_tabs = true,
                Change::TabList { .. } => has_tab_lists = true,
                Change::Group { .. } => has_groups = true,
                Change::PinnedFolder { .. } => has_folders = true,
                Change::Space { .. } => has_spaces = true,
                Change::Split { .. } => has_splits = true,
                Change::LocalFile { .. } => has_local_files = true,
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

        // Track structural tab mutations so metadata-only undos (e.g. rename) skip full-store passes.
        let mut tab_added_or_removed = false;
        let mut tab_removed = false;
        let mut tab_space_changed = false;
        let mut tab_pin_changed = false;
        let mut tab_folder_changed = false;
        let mut dirty_lists: HashSet<String> = HashSet::new();
        let mut live_added: Vec<String> = Vec::new();
        let mut live_removed: Vec<String> = Vec::new();

        // Apply changes directly to each map in RECORDS order (tabs, groups, pinnedFolders, spaces, splits, localFiles).
        if has_tabs {
            for change in &edit.changes {
                let Change::Tab { id, delta } = change else {
                    continue;
                };
                match delta {
                    TabDelta::Deleted { before, .. } => {
                        if self.tabs.contains_key(id) {
                            continue;
                        }
                        let space = before.space_id.as_str();
                        if !self.spaces.contains_key(space)
                            && !(is_incognito_space(space) && private_spaces.contains(space))
                        {
                            continue;
                        }
                        if !self.spaces.contains_key(space) && !window_private {
                            continue;
                        }
                        let mut restored = (**before).clone();
                        if !self.windows.contains_key(&restored.window_id) {
                            restored.window_id = window_id.to_owned();
                        }
                        restored.navigation = None;
                        restored.adopt_id = None;
                        restored.wake_adopt_id = Some(format!("restore:{}", restored.id));
                        restored.unloaded = Some(true);
                        let new_list_key = self.tab_list_key(&restored);
                        tab_added_or_removed = true;
                        if restored.pinned_page() {
                            tab_pin_changed = true;
                        }
                        if restored.folder_id.is_some() {
                            tab_folder_changed = true;
                        }
                        dirty_lists.insert(new_list_key);
                        live_added.push(id.clone());
                        self.tabs.set(id.clone(), restored);
                    }
                    TabDelta::Created(after) => {
                        let Some(current) = self.tabs.get(id) else {
                            continue;
                        };
                        if !same_created_tab(current, after) && current != after.as_ref() {
                            continue;
                        }
                        let prev_list_key = self.tab_list_key(current);
                        tab_added_or_removed = true;
                        tab_removed = true;
                        if current.pinned_page() {
                            tab_pin_changed = true;
                        }
                        if current.folder_id.is_some() {
                            tab_folder_changed = true;
                        }
                        dirty_lists.insert(prev_list_key);
                        live_removed.push(id.clone());
                        self.tabs.remove_discard(id);
                    }
                    TabDelta::Modified {
                        loaded_before,
                        unloaded_after,
                        fields,
                    } => {
                        let Some(prev_tab) = self.tabs.get(id) else {
                            continue;
                        };
                        let target_space = target_space_after_tab_reversal(prev_tab, fields);
                        if !self.spaces.contains_key(target_space)
                            && !(is_incognito_space(target_space)
                                && private_spaces.contains(target_space))
                        {
                            continue;
                        }
                        let unloaded_close =
                            *loaded_before && *unloaded_after && prev_tab.unloaded == Some(true);
                        if unloaded_close
                            && !self.spaces.contains_key(target_space)
                            && !window_private
                        {
                            continue;
                        }
                        let prev_list_key = self.tab_list_key(prev_tab);
                        let pspace = prev_tab.space_id.clone();
                        let pwin = prev_tab.window_id.clone();
                        let ppin = prev_tab.pinned;
                        let prow = prev_tab.pinned_row;
                        let pfolder = prev_tab.folder_id.clone();

                        let tab = self.tabs.get_mut(id).expect("checked above");
                        let mut changed = apply_tab_field_reversals(tab, fields);
                        if unloaded_close {
                            if !self.windows.contains_key(&tab.window_id) {
                                tab.window_id = window_id.to_owned();
                            }
                            tab.navigation = None;
                            tab.adopt_id = None;
                            tab.wake_adopt_id = Some(format!("restore:{}", tab.id));
                            tab.unloaded = Some(true);
                            changed = true;
                        }
                        if !changed {
                            continue;
                        }
                        let new_space = tab.space_id.clone();
                        let new_win = tab.window_id.clone();
                        let new_pin = tab.pinned;
                        let new_row = tab.pinned_row;
                        let new_folder = tab.folder_id.clone();
                        if pspace != new_space {
                            tab_space_changed = true;
                            tab_pin_changed = true;
                            if new_folder.is_some() {
                                tab_folder_changed = true;
                            }
                        }
                        if ppin != new_pin || prow != new_row {
                            tab_pin_changed = true;
                            if new_folder.is_some() {
                                tab_folder_changed = true;
                            }
                        }
                        if pfolder != new_folder {
                            tab_folder_changed = true;
                        }
                        if pspace != new_space
                            || pwin != new_win
                            || ppin != new_pin
                            || prow != new_row
                            || pfolder != new_folder
                        {
                            let new_list_key = self.tab_list_key(&self.tabs[id]);
                            dirty_lists.insert(prev_list_key);
                            dirty_lists.insert(new_list_key);
                        }
                    }
                }
            }
        }
        if has_groups {
            for change in &edit.changes {
                if let Change::Group { id, before, after } = change {
                    apply_record_change(&mut self.groups, id, before, after, |_| true);
                }
            }
        }
        if has_folders {
            for change in &edit.changes {
                if let Change::PinnedFolder { id, before, after } = change {
                    apply_record_change(&mut self.pinned_folders, id, before, after, |_| true);
                }
            }
        }
        if has_spaces {
            for change in &edit.changes {
                if let Change::Space { id, before, after } = change {
                    // A deleted space is never recreated: its native profile may be gone already.
                    if !self.spaces.contains_key(id) {
                        continue;
                    }
                    apply_record_change(&mut self.spaces, id, before, after, |_| true);
                }
            }
        }
        if has_splits {
            for change in &edit.changes {
                if let Change::Split { id, before, after } = change {
                    apply_record_change(&mut self.splits, id, before, after, |_| true);
                }
            }
        }
        if has_local_files {
            let spaces = &self.spaces;
            for change in &edit.changes {
                if let Change::LocalFile { id, before, after } = change {
                    apply_record_change(&mut self.local_files, id, before, after, |pin| {
                        spaces.contains_key(&pin.space_id)
                    });
                }
            }
        }
        if has_folders || has_spaces || tab_folder_changed || edit.folder_order.is_some() {
            self.prune_pinned_folders();
        }
        if let (Some((before, after)), Some(currently)) = (&edit.folder_order, &before_folder_order)
        {
            let order = reverse_order(currently, before, after, &|id| {
                self.pinned_folders.contains_key(id)
            });
            let mut rest = self.pinned_folders.take_inner();
            let mut next: IndexMap<String, PinnedFolder> = order
                .iter()
                .filter_map(|id| rest.shift_remove(id).map(|f| (id.clone(), f)))
                .collect();
            next.extend(rest);
            self.pinned_folders.replace_all(next);
        }
        // A newer group assignment wins when undoing a close brings back an older group.
        if has_groups || tab_removed || tab_space_changed || tab_pin_changed {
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
            self.groups.replace_all(reconciled);
        }
        let filter_lists =
            tab_removed || tab_space_changed || tab_pin_changed || has_folders || has_groups;
        if has_tab_lists {
            let mut tab_lists = self.tab_lists.take_inner();
            for c in &edit.changes {
                let Change::TabList { id, delta } = c else {
                    continue;
                };
                let belongs = |tid: &str| {
                    self.tabs
                        .get(tid)
                        .is_some_and(|t| self.tab_list_key_ref(t) == id.as_str())
                };
                let list = tab_lists.entry(id.clone()).or_default();
                let need_filter = filter_lists || matches!(delta, ListDelta::NoOrderChange);
                delta.apply_in_place(list, need_filter, &belongs);
                dirty_lists.insert(id.clone());
            }
            self.tab_lists.replace_all(tab_lists);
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
            let mut tab_lists = self.tab_lists.take_inner();
            for (key, ids) in tab_lists.iter_mut() {
                if !all_lists_dirty && !dirty_lists.contains(key.as_str()) {
                    continue;
                }
                if filter_lists || !has_tab_lists {
                    ids.retain(|id| {
                        self.tabs
                            .get(id)
                            .is_some_and(|t| self.tab_list_key_ref(t) == key.as_str())
                    });
                }
                if !tab_to_group.is_empty() && ids.len() > 1 {
                    // Only groups whose members aren't already contiguous need `place_block`.
                    // Because reconciled groups are disjoint, moving an earlier non-contiguous
                    // group can never split an already-contiguous group.
                    let mut spans: HashMap<usize, (usize, usize, usize)> = HashMap::new();
                    for (pos, id) in ids.iter().enumerate() {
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
                            let members: Vec<String> = ids
                                .iter()
                                .filter(|id| member_set.contains(id.as_str()))
                                .cloned()
                                .collect();
                            if !members.is_empty() {
                                *ids = place_block(ids, &members, None);
                            }
                        }
                    }
                }
                order_sections_in_place(ids, &self.tabs, &self.groups, &self.pinned_folders);
            }
            tab_lists.retain(|_, ids| !ids.is_empty());
            self.tab_lists.replace_all(tab_lists);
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
            let next = sanitize_splits(&self.splits, &self.tabs);
            self.splits.replace_all(next);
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

    use serde_json::json;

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
    fn list_delta_compact_variants_round_trip_on_large_lists() {
        let base: Vec<String> = (0..200).map(|i| format!("t{i}")).collect();

        // Single deletion -> ListDelta::Removed
        let mut after_del = base.clone();
        after_del.remove(100);
        let delta = ListDelta::diff(&base, &after_del).unwrap();
        assert!(matches!(delta, ListDelta::Removed { ref runs } if runs.len() == 1));
        let mut restored = after_del.clone();
        delta.apply_in_place(&mut restored, true, &|_| true);
        assert_eq!(restored, base);

        // Single deletion followed by closing immediate next neighbor still restores in place
        let mut after_neighbor_closed = after_del.clone();
        after_neighbor_closed.remove(100); // removes t101
        delta.apply_in_place(&mut after_neighbor_closed, true, &|id| id != "t101");
        let mut expected = base.clone();
        expected.remove(101);
        assert_eq!(after_neighbor_closed, expected);

        // Forward single-tab move -> ListDelta::BlockMove
        let mut after_fwd = base.clone();
        let moved = after_fwd.remove(20);
        after_fwd.insert(150, moved);
        let delta = ListDelta::diff(&base, &after_fwd).unwrap();
        assert!(matches!(delta, ListDelta::BlockMove { ref block, .. } if block == &["t20"]));
        let mut restored = after_fwd.clone();
        delta.apply_in_place(&mut restored, true, &|_| true);
        assert_eq!(restored, base);

        // Backward single-tab move -> ListDelta::BlockMove
        let mut after_bwd = base.clone();
        let moved = after_bwd.remove(180);
        after_bwd.insert(10, moved);
        let delta = ListDelta::diff(&base, &after_bwd).unwrap();
        assert!(matches!(delta, ListDelta::BlockMove { ref block, .. } if block == &["t180"]));
        let mut restored = after_bwd.clone();
        delta.apply_in_place(&mut restored, true, &|_| true);
        assert_eq!(restored, base);

        // Backward move followed by later move of the same tab does not clobber the later move
        let mut moved_again = after_bwd.clone();
        let again = moved_again.remove(10);
        moved_again.insert(50, again);
        let expected_kept = moved_again.clone();
        delta.apply_in_place(&mut moved_again, true, &|_| true);
        assert_eq!(moved_again, expected_kept);

        // Block move (group of 5 tabs moved forward)
        let mut after_block = base.clone();
        let grp: Vec<String> = after_block.drain(15..20).collect();
        after_block.splice(100..100, grp);
        let delta = ListDelta::diff(&base, &after_block).unwrap();
        assert!(matches!(delta, ListDelta::BlockMove { ref block, .. } if block.len() == 5));
        let mut restored = after_block.clone();
        delta.apply_in_place(&mut restored, true, &|_| true);
        assert_eq!(restored, base);

        // Pure insertion -> ListDelta::NoOrderChange
        let mut after_ins = base.clone();
        after_ins.insert(50, "new_tab".to_owned());
        let delta = ListDelta::diff(&base, &after_ins).unwrap();
        assert_eq!(delta, ListDelta::NoOrderChange);
        let mut restored = after_ins;
        delta.apply_in_place(&mut restored, true, &|id| id != "new_tab");
        assert_eq!(restored, base);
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
