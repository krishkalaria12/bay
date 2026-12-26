//! Chrome's revisioned tab-strip transactions (store/tabStripSync.ts). The store owns its workspace; extensions'
//! changes become store commands, and the host runs the commands that make Chrome's strips match it.

use bay_state::{
    Browser,
    model::TabGroup,
    store::{GroupPatch, TabPlacement},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Tab {
    pub key: Option<String>,
    pub browser: i64,
    pub index: usize,
    pub active: bool,
    pub pinned: bool,
    pub group: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Group {
    pub id: String,
    pub title: String,
    pub color: Option<String>,
    pub collapsed: bool,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Strip {
    pub strip: i64,
    pub app_window: Option<String>,
    pub profile: String,
    pub tabs: Vec<Tab>,
    pub groups: Option<Vec<Group>>,
    pub active_picked_on_close: Option<bool>,
    pub closed: bool,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Transaction {
    rev: u64,
    cmd: Option<i64>,
    strips: Vec<Strip>,
    rejected: bool,
}

#[derive(Clone)]
struct Pending {
    id: i64,
    command: Value,
    makes: Option<String>,
}

/// Only external strip changes can mutate the workspace. A host snapshot
/// can unblock the next command without invalidating the browser UI.
#[derive(Debug, PartialEq, Eq)]
pub enum Update {
    Ignored,
    Snapshot,
    External,
}

/// Precomputed per-strip lookup indexes rebuilt only when `receive` updates strips or group bindings.
#[derive(Default)]
struct StripCache {
    /// Tab key -> index in `strip.tabs`.
    tab_index: HashMap<String, usize>,
    /// Cached `IndexMap` index hints into `Browser::tabs` parallel to `strip.tabs`.
    tab_b_indices: Vec<usize>,
    /// Store group ID -> (engine token, index in `strip.groups`).
    bound_by_group: HashMap<String, (String, usize)>,
    /// Generation tag per tab in `strip.tabs` to deduplicate group claims without allocations.
    seen_gen: Vec<u32>,
    /// Count of unpinned tabs in `strip.tabs` that carry an engine group token.
    unpinned_grouped_count: usize,
    /// Index of the first active tab in `strip.tabs` (if any).
    active_tab_idx: Option<usize>,
}

#[derive(Default)]
pub struct Strips {
    revision: Option<u64>,
    strips: BTreeMap<i64, Strip>,
    seen: BTreeSet<String>,
    groups: BTreeMap<String, String>,
    pending: BTreeMap<i64, Pending>,
    rejected: BTreeMap<i64, Value>,
    next: i64,
    caches_dirty: bool,
    strip_caches: BTreeMap<i64, StripCache>,
    /// Tab key -> (strip id, index in `strip.tabs`) when keys are unique across strips.
    tab_locations: HashMap<String, (i64, usize)>,
    duplicate_tab_across_strips: bool,
    check_gen: u32,
}

impl Strips {
    /// A transaction is applied at most once. Host and acknowledged changes only update the engine snapshot.
    pub fn receive(&mut self, b: &mut Browser, value: Value) -> Update {
        let Ok(tx) = serde_json::from_value::<Transaction>(value) else {
            return Update::Ignored;
        };
        if self.revision.is_some_and(|rev| tx.rev <= rev) {
            return Update::Ignored;
        }
        self.revision = Some(tx.rev);
        let acknowledged = tx.cmd.and_then(|id| {
            self.pending
                .iter()
                .find(|(_, p)| p.id == id)
                .map(|(strip, _)| *strip)
        });
        let pending = acknowledged.and_then(|strip| self.pending.remove(&strip));
        if let Some(pending) = &pending {
            let strip = pending.command["strip"].as_i64().unwrap_or_default();
            if tx.rejected {
                self.rejected.insert(strip, pending.command.clone());
            }
            if let Some(makes) = &pending.makes {
                let keys = pending.command["keys"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default();
                if let Some(token) = tx
                    .strips
                    .iter()
                    .flat_map(|s| &s.tabs)
                    .find(|t| {
                        t.key
                            .as_ref()
                            .is_some_and(|k| keys.iter().any(|x| x.as_str() == Some(k)))
                    })
                    .and_then(|t| t.group.clone())
                {
                    self.groups.insert(token, makes.clone());
                }
            }
        }
        for after in tx.strips {
            if after.closed {
                self.strips.remove(&after.strip);
                self.pending.remove(&after.strip);
                self.rejected.remove(&after.strip);
                continue;
            }
            let before = self.strips.remove(&after.strip);
            if tx.cmd.is_none() {
                self.external(b, before.as_ref(), &after);
            }
            for key in after.tabs.iter().filter_map(|t| t.key.as_ref()) {
                if !self.seen.contains(key) {
                    self.seen.insert(key.clone());
                }
            }
            self.strips.insert(after.strip, after);
        }
        self.caches_dirty = true;
        if tx.cmd.is_some() {
            Update::Snapshot
        } else {
            Update::External
        }
    }

    fn external(&mut self, b: &mut Browser, before: Option<&Strip>, after: &Strip) {
        // An activation doesn't move, pin or regroup tabs. Skip rebuilding
        // the order and membership maps for the whole window on every switch.
        if before.is_some_and(|old| same_layout(old, after)) {
            self.follow_selection(b, before, after, None);
            return;
        }
        let previous: BTreeMap<&str, &Tab> = before
            .into_iter()
            .flat_map(|s| &s.tabs)
            .filter_map(|t| Some((t.key.as_deref()?, t)))
            .collect();
        let home = after
            .app_window
            .as_deref()
            .filter(|w| b.windows.contains_key(*w))
            .map(str::to_owned)
            .or_else(|| {
                after
                    .tabs
                    .iter()
                    .filter_map(|t| t.key.as_ref().and_then(|k| b.tabs.get(k)))
                    .map(|t| t.window_id.clone())
                    .next()
            });
        let pending = self.pending.get(&after.strip);
        let pending_keys = |op: &str| -> BTreeSet<String> {
            pending
                .filter(|p| p.command["op"] == op)
                .and_then(|p| p.command["keys"].as_array())
                .into_iter()
                .flatten()
                .filter_map(|key| key.as_str().map(str::to_owned))
                .collect()
        };
        let arranged = pending_keys("arrange");
        let grouped = pending_keys("group");
        let now: Vec<&Tab> = after
            .tabs
            .iter()
            .filter(|t| t.key.as_ref().is_some_and(|k| b.tabs.contains_key(k)))
            .collect();
        let mut taken = BTreeSet::new();
        for t in &now {
            let key = t.key.as_deref().unwrap_or_default();
            let tab = &b.tabs[key];
            let first = !self.seen.contains(key)
                && tab
                    .adopt_id
                    .as_deref()
                    .is_some_and(|a| a.starts_with("tab:"));
            let moved = home.as_ref().is_some_and(|w| {
                tab.window_id != *w && b.engine_profile(&tab.space_id) == after.profile
            }) && !previous.contains_key(key);
            if moved && let Some(home) = &home {
                b.move_tabs_to_window(&[key.to_owned()], Some(home));
            }
            if first || moved {
                taken.insert(key.to_owned());
            }
        }
        let followed: Vec<&Tab> = now
            .iter()
            .copied()
            .filter(|t| {
                let key = t.key.as_deref().unwrap_or_default();
                previous.contains_key(key) || taken.contains(key)
            })
            .collect();
        {
            let movable: Vec<&Tab> = followed
                .iter()
                .copied()
                .filter(|t| !arranged.contains(t.key.as_deref().unwrap_or_default()))
                .collect();
            let mut kept = kept_order(&movable, &previous, b);
            kept.extend(arranged.iter().cloned());
            let mut settled = kept.clone();
            for t in movable.iter().rev() {
                let key = t.key.as_deref().unwrap_or_default();
                let pin_changed = b.tabs[key].pinned != t.pinned
                    && (taken.contains(key)
                        || previous.get(key).is_some_and(|p| p.pinned != t.pinned));
                if kept.contains(key) && !pin_changed {
                    continue;
                }
                if pin_changed && b.split_of(key).is_some() {
                    continue;
                }
                let Some(list) = b.list_of_tab(key) else {
                    continue;
                };
                let i = now.iter().position(|x| x.key == t.key).unwrap_or_default();
                let panes = b
                    .split_of(key)
                    .map(|s| s.tab_ids.clone())
                    .unwrap_or_else(|| vec![key.to_owned()]);
                let before_id = now[i + 1..]
                    .iter()
                    .filter_map(|x| x.key.as_ref())
                    .find(|id| {
                        settled.contains(*id) && list.tab_ids.contains(id) && !panes.contains(id)
                    })
                    .cloned();
                let group = if after.groups.is_some() {
                    t.group.as_ref().and_then(|g| self.groups.get(g)).cloned()
                } else {
                    b.group_of(key).map(|g| g.id.clone())
                };
                b.place_tabs(
                    &panes,
                    TabPlacement {
                        pinned: if pin_changed {
                            t.pinned
                        } else {
                            b.tabs[key].pinned
                        },
                        before_id,
                        group_id: group,
                        ..Default::default()
                    },
                );
                settled.insert(key.to_owned());
            }
        }
        if let Some(looks) = &after.groups {
            for t in &followed {
                let key = t.key.as_deref().unwrap_or_default();
                if grouped.contains(key) || b.tabs[key].pinned || b.split_of(key).is_some() {
                    continue;
                }
                if previous.get(key).is_some_and(|p| p.group == t.group) && !taken.contains(key) {
                    continue;
                }
                if let Some(token) = &t.group {
                    let group = self
                        .groups
                        .get(token)
                        .filter(|id| b.groups.contains_key(*id))
                        .cloned()
                        .or_else(|| {
                            let members: Vec<String> = now
                                .iter()
                                .filter(|x| x.group.as_ref() == Some(token))
                                .filter_map(|x| x.key.clone())
                                .filter(|k| !b.tabs[k].pinned)
                                .collect();
                            let look = looks.iter().find(|g| g.id == *token);
                            let made = b.create_group(
                                &members,
                                look.map(|g| g.title.as_str()),
                                None,
                                look.and_then(|g| g.color.clone()),
                            )?;
                            self.groups.insert(token.clone(), made.clone());
                            Some(made)
                        });
                    if let Some(group) = group
                        && b.group_of(key).is_none_or(|g| g.id != group)
                    {
                        b.add_tabs_to_group(&group, &[key.to_owned()]);
                    }
                } else {
                    b.remove_tabs_from_group(&[key.to_owned()]);
                }
            }
            for look in looks {
                let previous = before
                    .and_then(|s| s.groups.as_ref())
                    .and_then(|groups| groups.iter().find(|g| g.id == look.id));
                if previous == Some(look) {
                    continue;
                }
                if let Some(id) = self
                    .groups
                    .get(&look.id)
                    .filter(|id| b.groups.contains_key(*id))
                {
                    if b.groups[id].tab_ids.iter().any(|key| grouped.contains(key)) {
                        continue;
                    }
                    let color = look
                        .color
                        .clone()
                        .filter(|c| c != "grey" || b.groups[id].color.is_some());
                    b.update_group(
                        id,
                        GroupPatch {
                            name: Some(look.title.clone()),
                            color: Some(color),
                            collapsed: Some(look.collapsed),
                            ..Default::default()
                        },
                    );
                }
            }
        }
        self.follow_selection(b, before, after, Some(&taken));
    }

    fn follow_selection(
        &self,
        b: &mut Browser,
        before: Option<&Strip>,
        after: &Strip,
        taken: Option<&BTreeSet<String>>,
    ) {
        if self
            .pending
            .get(&after.strip)
            .is_some_and(|p| p.command["op"] == "activate")
        {
            return;
        }
        if let Some(active) = after
            .tabs
            .iter()
            .filter(|t| t.active)
            .filter_map(|t| t.key.as_ref())
            .find(|id| b.tabs.contains_key(*id))
        {
            let previous_active = before.and_then(|s| s.tabs.iter().find(|t| t.active));
            let left = after.active_picked_on_close.unwrap_or_else(|| {
                previous_active.is_some_and(|p| !after.tabs.iter().any(|t| t.browser == p.browser))
            });
            let changed = previous_active.and_then(|t| t.key.as_ref()) != Some(active);
            if (taken.is_some_and(|keys| keys.contains(active)) || changed && !left)
                && b.windows
                    .get(&b.tabs[active].window_id)
                    .is_some_and(|w| w.space_id == b.tabs[active].space_id)
            {
                b.activate(active, None);
            }
        }
    }

    fn rebuild_caches(&mut self) {
        self.strip_caches.clear();
        self.tab_locations.clear();
        self.duplicate_tab_across_strips = false;
        for (&strip_id, strip) in &self.strips {
            let mut tab_index = HashMap::with_capacity(strip.tabs.len());
            let mut unpinned_grouped_count = 0usize;
            let mut active_tab_idx = None;
            for (i, t) in strip.tabs.iter().enumerate() {
                if t.active && active_tab_idx.is_none() {
                    active_tab_idx = Some(i);
                }
                if !t.pinned && t.group.is_some() {
                    unpinned_grouped_count += 1;
                }
                if let Some(key) = &t.key {
                    tab_index.insert(key.clone(), i);
                    if self
                        .tab_locations
                        .insert(key.clone(), (strip_id, i))
                        .is_some()
                    {
                        self.duplicate_tab_across_strips = true;
                    }
                }
            }
            let mut bound_by_group = HashMap::new();
            if let Some(looks) = &strip.groups {
                let look_idx: HashMap<&str, usize> = looks
                    .iter()
                    .enumerate()
                    .map(|(idx, l)| (l.id.as_str(), idx))
                    .collect();
                for (token, gid) in &self.groups {
                    if let Some(&lidx) = look_idx.get(token.as_str()) {
                        bound_by_group
                            .entry(gid.clone())
                            .or_insert_with(|| (token.clone(), lidx));
                    }
                }
            }
            self.strip_caches.insert(
                strip_id,
                StripCache {
                    tab_index,
                    tab_b_indices: vec![usize::MAX; strip.tabs.len()],
                    bound_by_group,
                    seen_gen: vec![0; strip.tabs.len()],
                    unpinned_grouped_count,
                    active_tab_idx,
                },
            );
        }
        self.caches_dirty = false;
    }

    /// One command per strip in flight. A rejected command waits for the desired state to change before retrying.
    pub fn commands(&mut self, b: &Browser) -> Vec<(i64, Value)> {
        if self.strips.is_empty() {
            return Vec::new();
        }
        if self.caches_dirty {
            self.rebuild_caches();
        }

        // Phase 1: Zero-allocation arrange check per eligible strip using cached `Browser::tabs` index hints.
        // Strips that pass arrange check enter Phase 2 (shared single-pass group verification).
        // Strips that fail arrange check go straight to the full `next_command` slow path.
        let mut eligible_ids: Vec<i64> = Vec::new();
        let mut fast_arrange_ok: Vec<bool> = Vec::new();
        let mut fast_group_ok: Vec<bool> = Vec::new();
        let mut matched_grouped: Vec<usize> = Vec::new();
        let mut any_needs_group_check = false;

        for (&strip_id, strip) in &self.strips {
            if self.pending.contains_key(&strip_id) {
                continue;
            }
            let Some(cache) = self.strip_caches.get_mut(&strip_id) else {
                eligible_ids.push(strip_id);
                fast_arrange_ok.push(false);
                fast_group_ok.push(false);
                matched_grouped.push(0);
                continue;
            };
            let arrange_ok = check_arrange_fast(b, strip, cache);
            let group_ok = arrange_ok && !self.duplicate_tab_across_strips;
            if group_ok && strip.groups.is_some() {
                any_needs_group_check = true;
            }
            eligible_ids.push(strip_id);
            fast_arrange_ok.push(arrange_ok);
            fast_group_ok.push(group_ok);
            matched_grouped.push(0);
        }

        if eligible_ids.is_empty() {
            return Vec::new();
        }

        // Phase 2: Shared single-pass O(Σ|g|) group check across all fast-path strips.
        if any_needs_group_check && !b.groups.is_empty() {
            self.check_gen = self.check_gen.wrapping_add(1);
            if self.check_gen == 0 {
                for cache in self.strip_caches.values_mut() {
                    cache.seen_gen.fill(0);
                }
                self.check_gen = 1;
            }
            let epoch = self.check_gen;
            for g in b.groups.values() {
                for tid in &g.tab_ids {
                    let Some(&(strip_id, tab_idx)) = self.tab_locations.get(tid.as_str()) else {
                        continue;
                    };
                    let Ok(slot) = eligible_ids.binary_search(&strip_id) else {
                        continue;
                    };
                    if !fast_group_ok[slot] {
                        continue;
                    }
                    let strip = &self.strips[&strip_id];
                    let Some(looks) = &strip.groups else {
                        continue;
                    };
                    let cache = self.strip_caches.get_mut(&strip_id).expect("cached strip");
                    // Deduplicate repeated tab claims across groups (first group wins, like `Browser::group_of`).
                    if cache.seen_gen[tab_idx] == epoch {
                        continue;
                    }
                    cache.seen_gen[tab_idx] = epoch;
                    let st = &strip.tabs[tab_idx];
                    if st.pinned {
                        continue;
                    }
                    let Some((bound_token, look_idx)) = cache.bound_by_group.get(&g.id) else {
                        fast_group_ok[slot] = false;
                        continue;
                    };
                    if st.group.as_deref() != Some(bound_token.as_str())
                        || !look_matches(&looks[*look_idx], g)
                    {
                        fast_group_ok[slot] = false;
                        continue;
                    }
                    matched_grouped[slot] += 1;
                }
            }
        }

        // Phase 3: Fast active check for strips passing Phases 1 & 2, or shared-index slow path otherwise.
        let mut out = Vec::new();
        let mut shared_group_of: Option<HashMap<&str, &TabGroup>> = None;
        for (slot, &strip_id) in eligible_ids.iter().enumerate() {
            let strip = &self.strips[&strip_id];
            let group_verified = fast_group_ok[slot]
                && match &strip.groups {
                    None => true,
                    Some(_) => {
                        let cache = &self.strip_caches[&strip_id];
                        matched_grouped[slot] == cache.unpinned_grouped_count
                    }
                };
            let next_cmd = if fast_arrange_ok[slot] && group_verified {
                let cache = &self.strip_caches[&strip_id];
                check_active_fast(b, strip, cache)
            } else {
                next_command(b, strip, &self.groups, &mut shared_group_of)
            };
            let Some((command, makes)) = next_cmd else {
                continue;
            };
            if self.rejected.get(&strip_id) == Some(&command) {
                continue;
            }
            self.rejected.remove(&strip_id);
            self.next += 1;
            self.pending.insert(
                strip_id,
                Pending {
                    id: self.next,
                    command: command.clone(),
                    makes,
                },
            );
            out.push((self.next, command));
        }
        out
    }
}

fn look_matches(look: &Group, g: &TabGroup) -> bool {
    look.title == g.name
        && look.color.as_deref().unwrap_or("grey") == g.color.as_deref().unwrap_or("grey")
        && look.collapsed == g.collapsed
}

/// Returns `true` iff `strip.tabs` is already arranged identically to `Browser`'s list order and
/// pin state, with every tab present in `b.tabs`. Uses cached `IndexMap` index hints for zero hashing.
fn check_arrange_fast(b: &Browser, strip: &Strip, cache: &mut StripCache) -> bool {
    if strip.tabs.is_empty() {
        return false;
    }
    let lead_idx = cache.active_tab_idx.unwrap_or(0);
    let Some(lead_key) = strip.tabs[lead_idx].key.as_deref() else {
        return false;
    };
    let lead_tab = match b.tabs.get_index(cache.tab_b_indices[lead_idx]) {
        Some((k, t)) if k == lead_key => t,
        _ => match b.tabs.get_full(lead_key) {
            Some((new_idx, _, t)) => {
                cache.tab_b_indices[lead_idx] = new_idx;
                t
            }
            None => return false,
        },
    };
    let list_key = b.tab_list_key(lead_tab);
    let lead_list = b.list_ids(&list_key);
    if strip.tabs.len() != lead_list.len() {
        return false;
    }
    let mut seen_unpinned = false;
    for (i, (st, list_id)) in strip.tabs.iter().zip(lead_list.iter()).enumerate() {
        if st.key.as_deref() != Some(list_id.as_str()) {
            return false;
        }
        let hint = cache.tab_b_indices[i];
        let t = match b.tabs.get_index(hint) {
            Some((k, t)) if k == list_id => t,
            _ => match b.tabs.get_full(list_id) {
                Some((new_idx, _, t)) => {
                    cache.tab_b_indices[i] = new_idx;
                    t
                }
                None => return false,
            },
        };
        if t.pinned != st.pinned {
            return false;
        }
        if t.pinned {
            if seen_unpinned {
                return false;
            }
        } else {
            seen_unpinned = true;
        }
    }
    true
}

/// Fast active-tab check when arrange and group checks already passed with zero allocations.
fn check_active_fast(
    b: &Browser,
    strip: &Strip,
    cache: &StripCache,
) -> Option<(Value, Option<String>)> {
    let lead_idx = cache.active_tab_idx.unwrap_or(0);
    let lead_tab = b.tabs.get_index(cache.tab_b_indices[lead_idx])?.1;
    let window = b.windows.get(&lead_tab.window_id)?;
    let active = window
        .active_tab_ids
        .get(&window.space_id)
        .filter(|id| cache.tab_index.contains_key(id.as_str()))
        .or_else(|| {
            cache
                .tab_b_indices
                .iter()
                .filter_map(|&b_idx| b.tabs.get_index(b_idx).map(|(_, t)| &t.space_id))
                .filter_map(|space| window.active_tab_ids.get(space))
                .find(|id| cache.tab_index.contains_key(id.as_str()))
        });
    let actual_active = cache
        .active_tab_idx
        .and_then(|i| strip.tabs[i].key.as_ref());
    if active != actual_active
        && let Some(active) = active
    {
        return Some((
            json!({"op":"activate","strip":strip.strip,"key":active}),
            None,
        ));
    }
    None
}

fn same_layout(before: &Strip, after: &Strip) -> bool {
    before.app_window == after.app_window
        && before.profile == after.profile
        && before.groups == after.groups
        && before.tabs.len() == after.tabs.len()
        && before.tabs.iter().zip(&after.tabs).all(|(a, b)| {
            a.browser == b.browser
                && a.key == b.key
                && a.index == b.index
                && a.pinned == b.pinned
                && a.group == b.group
        })
}

/// The heaviest run that kept its order. Groups weigh more, so a tab moved into one joins it, rather than pulling
/// one of its members out (keptOrder).
fn kept_order(tabs: &[&Tab], previous: &BTreeMap<&str, &Tab>, b: &Browser) -> BTreeSet<String> {
    let stayed: Vec<&Tab> = tabs
        .iter()
        .copied()
        .filter(|t| t.key.as_deref().is_some_and(|k| previous.contains_key(k)))
        .collect();
    // Insertion and close usually leave all surviving tabs in order. The
    // weighted subsequence search is only needed for a genuine reorder.
    let indices: Vec<usize> = stayed
        .iter()
        .map(|t| previous[t.key.as_deref().unwrap_or_default()].index)
        .collect();
    if indices.windows(2).all(|pair| pair[0] < pair[1]) {
        return stayed.into_iter().filter_map(|t| t.key.clone()).collect();
    }
    let mut scores = vec![0; stayed.len()];
    let mut back = vec![None; stayed.len()];
    let mut end = None;
    for (i, t) in stayed.iter().enumerate() {
        let key = t.key.as_deref().unwrap_or_default();
        let weight = if b.group_of(key).is_some() { 2 } else { 1 };
        scores[i] = weight;
        for j in 0..i {
            if indices[j] < indices[i] && scores[j] + weight > scores[i] {
                scores[i] = scores[j] + weight;
                back[i] = Some(j);
            }
        }
        if end.is_none_or(|j| scores[i] > scores[j]) {
            end = Some(i);
        }
    }
    let mut kept = BTreeSet::new();
    while let Some(i) = end {
        if let Some(key) = &stayed[i].key {
            kept.insert(key.clone());
        }
        end = back[i];
    }
    kept
}

fn next_command<'b>(
    b: &'b Browser,
    strip: &Strip,
    groups: &BTreeMap<String, String>,
    shared_group_of: &mut Option<HashMap<&'b str, &'b TabGroup>>,
) -> Option<(Value, Option<String>)> {
    let known: Vec<&Tab> = strip
        .tabs
        .iter()
        .filter(|t| t.key.as_ref().is_some_and(|k| b.tabs.contains_key(k)))
        .collect();
    let lead = known
        .iter()
        .find(|t| t.active)
        .or_else(|| known.first())?
        .key
        .as_ref()?;
    let tab = b.tabs.get(lead)?;
    let in_strip: HashSet<&String> = known.iter().filter_map(|t| t.key.as_ref()).collect();
    // The lead's list, then the window's other tabs, each once: borrowed, and only the strip's.
    let mut listed = HashSet::with_capacity(in_strip.len());
    let mut all: Vec<&String> = b
        .list_ids(&b.tab_list_key(tab))
        .iter()
        .filter(|id| in_strip.contains(*id) && listed.insert(*id))
        .collect();
    if listed.len() < in_strip.len() {
        for id in b.tab_lists.values().flatten() {
            if in_strip.contains(id)
                && b.tabs.get(id).is_some_and(|t| t.window_id == tab.window_id)
                && listed.insert(id)
            {
                all.push(id);
                if listed.len() == in_strip.len() {
                    break;
                }
            }
        }
    }
    let mut keys = Vec::with_capacity(all.len());
    keys.extend(all.iter().copied().filter(|id| b.tabs[*id].pinned));
    let pinned = keys.len();
    keys.extend(all.into_iter().filter(|id| !b.tabs[*id].pinned));
    // Compare only planned tabs. Temporary Peek pages stay in Chrome's strip untouched.
    let planned = known
        .iter()
        .filter(|t| t.key.as_ref().is_some_and(|id| listed.contains(id)));
    let actual = planned.clone().filter_map(|t| t.key.as_ref());
    if !keys.iter().copied().eq(actual) || pinned != planned.filter(|t| t.pinned).count() {
        return Some((
            json!({"op":"arrange", "strip":strip.strip, "keys":keys,"pinned":pinned}),
            None,
        ));
    }
    if let Some(looks) = &strip.groups
        && (!b.groups.is_empty() || known.iter().any(|t| t.group.is_some()))
    {
        // Each tab's group (the first holding it, as Browser::group_of), built once across all strips.
        let group_of = shared_group_of.get_or_insert_with(|| {
            let mut map = HashMap::new();
            for g in b.groups.values() {
                for id in &g.tab_ids {
                    map.entry(id.as_str()).or_insert(g);
                }
            }
            map
        });
        let known_group: HashMap<&str, Option<&String>> = known
            .iter()
            .filter_map(|t| Some((t.key.as_deref()?, t.group.as_ref())))
            .collect();
        let look_by_id: HashMap<&str, &Group> = looks.iter().map(|l| (l.id.as_str(), l)).collect();
        let mut bound_by_group: HashMap<&str, &String> = HashMap::new();
        for (token, id) in groups {
            if look_by_id.contains_key(token.as_str()) {
                bound_by_group.entry(id.as_str()).or_insert(token);
            }
        }
        let mut checked_look: HashSet<&str> = HashSet::new();
        for key in &keys {
            if b.tabs[*key].pinned {
                continue;
            }
            let token = known_group.get(key.as_str()).copied().flatten();
            let own = group_of.get(key.as_str()).copied();
            match own {
                Some(g) => {
                    let bound = bound_by_group.get(g.id.as_str()).copied();
                    let look_differs = if checked_look.insert(g.id.as_str()) {
                        let look = bound.and_then(|id| look_by_id.get(id.as_str()).copied());
                        look.is_none_or(|l| !look_matches(l, g))
                    } else {
                        false
                    };
                    if bound != token || look_differs {
                        let member_set: HashSet<&str> =
                            g.tab_ids.iter().map(String::as_str).collect();
                        let members: Vec<&String> = keys
                            .iter()
                            .copied()
                            .filter(|k| member_set.contains(k.as_str()) && !b.tabs[*k].pinned)
                            .collect();
                        return Some((
                            json!({"op":"group","strip":strip.strip,"keys":members,"group":bound.map_or("new", String::as_str),"title":g.name,"color":g.color.as_deref().unwrap_or("grey"),"collapsed":g.collapsed}),
                            bound.is_none().then(|| g.id.clone()),
                        ));
                    }
                }
                None if token.is_some() => {
                    return Some((
                        json!({"op":"group","strip":strip.strip,"keys":[key],"group":null}),
                        None,
                    ));
                }
                None => {}
            }
        }
    }
    let window = b.windows.get(&tab.window_id)?;
    let active = std::iter::once(&window.space_id)
        .chain(keys.iter().map(|id| &b.tabs[*id].space_id))
        .filter_map(|space| window.active_tab_ids.get(space))
        .find(|id| in_strip.contains(id));
    let actual_active = known.iter().find(|t| t.active).and_then(|t| t.key.as_ref());
    if active != actual_active
        && let Some(active) = active
    {
        return Some((
            json!({"op":"activate","strip":strip.strip,"key":active}),
            None,
        ));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use bay_state::store::{CreateWindow, NewTab, resolve_typed};

    fn fixture() -> (Browser, String, Vec<String>) {
        let mut b = Browser::new(resolve_typed, crate::clock::now_ms);
        let window = b.create_window(CreateWindow::default());
        for _ in 0..2 {
            b.new_tab(&window, NewTab::default());
        }
        let active = b.active_tab_id(&window, None).unwrap();
        let ids = b.list_of_tab(&active).unwrap().tab_ids;
        b.activate(ids.last().unwrap(), None);
        (b, window, ids)
    }
    fn tx(rev: u64, cmd: Value, b: &Browser, window: &str, ids: &[String], pins: usize) -> Value {
        let profile = b.engine_profile(&b.windows[window].space_id);
        json!({"rev":rev,"cmd":cmd,"strips":[{"strip":7,"appWindow":window,"profile":profile,"tabs":ids.iter().enumerate().map(|(i,id)|json!({"key":id,"browser":i+1,"index":i,"pinned":i<pins,"active":i==2})).collect::<Vec<_>>()}]})
    }
    #[test]
    fn selection_only_reports_respect_close_and_pending_activation() {
        let (mut b, window, ids) = fixture();
        let mut strips = Strips::default();
        let initial = tx(1, json!(-1), &b, &window, &ids, 0);
        assert_eq!(strips.receive(&mut b, initial), Update::Snapshot);
        let mut selected = tx(2, Value::Null, &b, &window, &ids, 0);
        selected["strips"][0]["tabs"][2]["active"] = json!(false);
        selected["strips"][0]["tabs"][0]["active"] = json!(true);
        assert_eq!(strips.receive(&mut b, selected), Update::External);
        assert_eq!(b.active_tab_id_ref(&window, None), Some(ids[0].as_str()));
        assert!(strips.commands(&b).is_empty());
        let mut picked = tx(3, Value::Null, &b, &window, &ids, 0);
        picked["strips"][0]["activePickedOnClose"] = json!(true);
        strips.receive(&mut b, picked);
        assert_eq!(b.active_tab_id_ref(&window, None), Some(ids[0].as_str()));
        assert_eq!(strips.commands(&b)[0].1["op"], "activate");
        let mut pending = tx(4, Value::Null, &b, &window, &ids, 0);
        pending["strips"][0]["tabs"][2]["active"] = json!(false);
        pending["strips"][0]["tabs"][1]["active"] = json!(true);
        strips.receive(&mut b, pending);
        assert_eq!(b.active_tab_id_ref(&window, None), Some(ids[0].as_str()));
        assert_eq!(b.list_of_tab(&ids[0]).unwrap().tab_ids, ids);
    }

    #[test]
    fn sends_store_order_then_waits_for_acknowledgment() {
        let (mut b, window, ids) = fixture();
        let mut s = Strips::default();
        let mut reversed = ids.clone();
        reversed.reverse();
        let report = tx(1, json!(-1), &b, &window, &reversed, 0);
        s.receive(&mut b, report);
        let commands = s.commands(&b);
        assert_eq!(commands[0].1["keys"], json!(ids));
        assert!(s.commands(&b).is_empty());
        let acknowledgment = tx(2, json!(commands[0].0), &b, &window, &ids, 0);
        assert_eq!(s.receive(&mut b, acknowledgment), Update::Snapshot);
        assert!(s.commands(&b).iter().all(|(_, c)| c["op"] != "arrange"));
    }
    #[test]
    fn temporary_peek_tabs_are_preserved_without_repeating_arrange() {
        let (mut b, window, ids) = fixture();
        let peek = b
            .open_peek(&ids[2], "https://peek.example/", None, None)
            .unwrap();
        let mut native = ids.clone();
        native.push(peek.clone());
        let mut s = Strips::default();
        let report = tx(1, json!(-1), &b, &window, &native, 0);
        s.receive(&mut b, report);
        assert!(s.commands(&b).iter().all(|(_, c)| c["op"] != "arrange"));
        let mut reversed = ids.clone();
        reversed.reverse();
        reversed.insert(1, peek.clone());
        let report = tx(2, json!(-1), &b, &window, &reversed, 0);
        s.receive(&mut b, report);
        let command = s
            .commands(&b)
            .into_iter()
            .find(|(_, c)| c["op"] == "arrange")
            .unwrap();
        assert_eq!(command.1["keys"], json!(ids));
        let report = tx(3, json!(command.0), &b, &window, &native, 0);
        s.receive(&mut b, report);
        assert!(s.commands(&b).iter().all(|(_, c)| c["op"] != "arrange"));
        assert!(b.tabs.contains_key(&peek));
        assert_eq!(b.list_of_tab(&ids[0]).unwrap().tab_ids, ids);
    }
    #[test]
    fn chrome_selecting_a_new_peek_page_keeps_its_opener_shown() {
        let (mut b, window, ids) = fixture();
        let mut s = Strips::default();
        let report = tx(1, json!(-1), &b, &window, &ids, 0);
        s.receive(&mut b, report);
        let peek = b
            .open_peek(&ids[2], "https://peek.example/", None, None)
            .unwrap();
        let mut native = ids.clone();
        native.push(peek.clone());
        let mut report = tx(2, Value::Null, &b, &window, &native, 0);
        report["strips"][0]["tabs"][2]["active"] = json!(false);
        report["strips"][0]["tabs"][3]["active"] = json!(true);
        s.receive(&mut b, report);
        assert_eq!(b.active_tab_id_ref(&window, None), Some(ids[2].as_str()));
        assert_eq!(b.shown_peek(&window).map(|p| &p.tab_id), Some(&peek));
        let command = s.commands(&b).remove(0);
        assert_eq!(command.1["op"], "activate");
        assert_eq!(command.1["key"], json!(ids[2]));
        let settled = tx(3, json!(command.0), &b, &window, &native, 0);
        s.receive(&mut b, settled);
        assert!(s.commands(&b).is_empty());
    }
    #[test]
    fn external_reorder_and_pin_become_workspace_order_and_pin() {
        let (mut b, window, ids) = fixture();
        let mut s = Strips::default();
        let first = tx(1, json!(-1), &b, &window, &ids, 0);
        s.receive(&mut b, first);
        let changed = vec![ids[2].clone(), ids[0].clone(), ids[1].clone()];
        let report = tx(2, Value::Null, &b, &window, &changed, 1);
        s.receive(&mut b, report);
        assert_eq!(b.list_of_tab(&ids[0]).unwrap().tab_ids, changed);
        assert!(b.tabs[&ids[2]].pinned);
        let stale = tx(1, Value::Null, &b, &window, &ids, 0);
        assert_eq!(s.receive(&mut b, stale), Update::Ignored);
        assert!(b.tabs[&ids[2]].pinned);
    }
    #[test]
    fn host_changes_do_not_reorder_the_workspace() {
        let (mut b, window, ids) = fixture();
        let mut s = Strips::default();
        let report = tx(1, json!(-1), &b, &window, &ids, 0);
        s.receive(&mut b, report);
        let mut reversed = ids.clone();
        reversed.reverse();
        let report = tx(2, json!(-1), &b, &window, &reversed, 0);
        s.receive(&mut b, report);
        assert_eq!(b.list_of_tab(&ids[0]).unwrap().tab_ids, ids);
    }
    #[test]
    fn extension_groups_import_their_name_color_and_collapse() {
        let (mut b, window, ids) = fixture();
        let mut s = Strips::default();
        let mut initial = tx(1, json!(-1), &b, &window, &ids, 0);
        initial["strips"][0]["groups"] = json!([]);
        s.receive(&mut b, initial);
        let mut report = tx(2, Value::Null, &b, &window, &ids, 0);
        report["strips"][0]["groups"] =
            json!([{"id":"chrome-group","title":"Read","color":"blue","collapsed":true}]);
        report["strips"][0]["tabs"][0]["group"] = json!("chrome-group");
        report["strips"][0]["tabs"][1]["group"] = json!("chrome-group");
        s.receive(&mut b, report);
        let group = b.group_of(&ids[0]).unwrap();
        assert_eq!(group.tab_ids, ids[..2]);
        assert_eq!(group.name, "Read");
        assert!(group.collapsed);
    }
    #[test]
    fn rejected_commands_do_not_retry_forever() {
        let (mut b, window, ids) = fixture();
        let mut s = Strips::default();
        let mut reversed = ids.clone();
        reversed.reverse();
        let report = tx(1, json!(-1), &b, &window, &reversed, 0);
        s.receive(&mut b, report);
        let commands = s.commands(&b);
        let mut report = tx(2, json!(commands[0].0), &b, &window, &reversed, 0);
        report["rejected"] = json!(true);
        s.receive(&mut b, report);
        assert!(s.commands(&b).is_empty());
    }
    #[test]
    fn unchanged_engine_group_looks_do_not_overwrite_unsent_local_edits() {
        let (mut b, window, ids) = fixture();
        let a = b.create_group(&ids[..1], Some("A"), None, None).unwrap();
        let other = b.create_group(&ids[1..], Some("B"), None, None).unwrap();
        let mut s = Strips::default();
        s.groups.insert("engine-a".into(), a.clone());
        s.groups.insert("engine-b".into(), other.clone());
        let mut initial = tx(1, json!(-1), &b, &window, &ids, 0);
        initial["strips"][0]["groups"] = json!([
            {"id":"engine-a","title":"A","color":"grey","collapsed":false},
            {"id":"engine-b","title":"B","color":"grey","collapsed":false}
        ]);
        initial["strips"][0]["tabs"][0]["group"] = json!("engine-a");
        initial["strips"][0]["tabs"][1]["group"] = json!("engine-b");
        initial["strips"][0]["tabs"][2]["group"] = json!("engine-b");
        s.receive(&mut b, initial.clone());
        b.update_group(
            &a,
            GroupPatch {
                name: Some("A edited".into()),
                ..Default::default()
            },
        );
        let commands = s.commands(&b);
        assert_eq!(commands[0].1["op"], "group");
        b.update_group(
            &other,
            GroupPatch {
                name: Some("B edited".into()),
                collapsed: Some(true),
                ..Default::default()
            },
        );
        let mut unrelated = initial.clone();
        unrelated["rev"] = json!(2);
        unrelated["cmd"] = Value::Null;
        s.receive(&mut b, unrelated);
        assert_eq!(b.groups[&other].name, "B edited");
        assert!(b.groups[&other].collapsed);
        let mut acknowledged = initial;
        acknowledged["rev"] = json!(3);
        acknowledged["cmd"] = json!(commands[0].0);
        acknowledged["strips"][0]["groups"][0]["title"] = json!("A edited");
        s.receive(&mut b, acknowledged);
        let next = s.commands(&b);
        assert_eq!(next[0].1["title"], "B edited");
        assert_eq!(next[0].1["collapsed"], true);
    }

    #[test]
    fn fast_path_matches_steady_state_and_detects_group_pin_order_and_active_changes() {
        let (mut b, window, ids) = fixture();
        let g = b
            .create_group(&ids[1..3], Some("Work"), None, Some("blue".into()))
            .unwrap();
        let mut s = Strips::default();
        s.groups.insert("eng-g".into(), g.clone());
        let mut snap = tx(1, json!(-1), &b, &window, &ids, 0);
        snap["strips"][0]["groups"] =
            json!([{"id":"eng-g","title":"Work","color":"blue","collapsed":false}]);
        snap["strips"][0]["tabs"][1]["group"] = json!("eng-g");
        snap["strips"][0]["tabs"][2]["group"] = json!("eng-g");
        s.receive(&mut b, snap.clone());

        // Steady state: non-layout metadata edit emits zero commands.
        assert!(s.commands(&b).is_empty());
        b.update_tab(
            &ids[0],
            bay_state::store::TabPatch {
                title: Some("New Page Title".into()),
                ..Default::default()
            },
            None,
        );
        assert!(s.commands(&b).is_empty());

        // Active tab change triggers activate command via fast active check.
        b.activate(&ids[0], Some(&window));
        let cmds = s.commands(&b);
        assert_eq!(cmds.len(), 1);
        assert_eq!(cmds[0].1["op"], "activate");
        assert_eq!(cmds[0].1["key"], json!(ids[0]));
        let mut ack = snap.clone();
        ack["rev"] = json!(2);
        ack["cmd"] = json!(cmds[0].0);
        ack["strips"][0]["tabs"][2]["active"] = json!(false);
        ack["strips"][0]["tabs"][0]["active"] = json!(true);
        s.receive(&mut b, ack.clone());
        assert!(s.commands(&b).is_empty());

        // Group metadata change triggers group command.
        b.update_group(
            &g,
            GroupPatch {
                collapsed: Some(true),
                ..Default::default()
            },
        );
        let cmds = s.commands(&b);
        assert_eq!(cmds.len(), 1);
        assert_eq!(cmds[0].1["op"], "group");
        assert_eq!(cmds[0].1["collapsed"], json!(true));
        let mut ack2 = ack;
        ack2["rev"] = json!(3);
        ack2["cmd"] = json!(cmds[0].0);
        ack2["strips"][0]["groups"][0]["collapsed"] = json!(true);
        s.receive(&mut b, ack2.clone());
        assert!(s.commands(&b).is_empty());

        // Ungrouping triggers group=null command.
        b.ungroup(&g);
        let cmds = s.commands(&b);
        assert_eq!(cmds.len(), 1);
        assert_eq!(cmds[0].1["op"], "group");
        assert_eq!(cmds[0].1["group"], Value::Null);
    }
}
