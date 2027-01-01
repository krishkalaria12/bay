//! Split View: two to four tabs side by side, one row in their list (store/splits.ts).

use std::collections::HashSet;

use indexmap::IndexMap;

use super::groups::{leave_groups, sync_group_order};
use super::model::TabList;
use super::tracked_map::TrackedMap;
use super::{Browser, MAX_SPLIT_PANES};
use crate::model::{SplitStack, SplitView, Tab};

use crate::number::JsNumber;

/// A part of a split along its orientation: its share, and its panes across it, each with its share of the slot.
#[derive(Clone, Debug, PartialEq)]
pub struct Slot {
    pub share: f64,
    pub panes: Vec<(String, f64)>,
}

impl Slot {
    fn one(tab_id: &str) -> Self {
        Self {
            share: 1.,
            panes: vec![(tab_id.to_owned(), 1.)],
        }
    }
}

/// A split's slots, in its tabs' order. Shares that don't fit its panes are equal ones.
pub fn slots_of(split: &SplitView) -> Vec<Slot> {
    let mut slots = Vec::new();
    let mut i = 0;
    while let Some(id) = split.tab_ids.get(i) {
        let stack = split.stacks.iter().find_map(|stack| {
            let ids = split.tab_ids.get(i..i + stack.sizes.len())?;
            (stack.index.0 == i as f64 && ids.len() > 1).then_some((ids, &stack.sizes))
        });
        let slot = match stack {
            Some((ids, sizes)) => Slot {
                share: 1.,
                panes: ids.iter().cloned().zip(sizes.iter().map(|s| s.0)).collect(),
            },
            None => Slot::one(id),
        };
        i += slot.panes.len();
        slots.push(slot);
    }
    if split.sizes.len() == slots.len() {
        for (slot, size) in slots.iter_mut().zip(&split.sizes) {
            slot.share = size.0;
        }
    } else {
        even(slots.iter_mut().map(|slot| &mut slot.share));
    }
    slots
}

fn equal(n: usize) -> Vec<JsNumber> {
    vec![JsNumber(1.0 / n as f64); n]
}

/// Gives each the same share.
fn even<'a>(shares: impl ExactSizeIterator<Item = &'a mut f64>) {
    let each = 1. / shares.len().max(1) as f64;
    shares.for_each(|share| *share = each);
}

/// What's left shares the room as it did.
fn fill(mut shares: Vec<&mut f64>) {
    let total: f64 = shares.iter().map(|share| **share).sum();
    if total.is_finite() && total > 0. {
        shares.iter_mut().for_each(|share| **share /= total);
    } else {
        even(shares.into_iter());
    }
}

fn across(orientation: &str) -> &'static str {
    if orientation == "horizontal" {
        "vertical"
    } else {
        "horizontal"
    }
}

/// The split with these slots. A stack left alone is a split the other way.
fn arrange(split: &SplitView, mut slots: Vec<Slot>) -> SplitView {
    let mut orientation = split.orientation.clone();
    if slots.len() == 1 {
        orientation = across(&orientation).to_owned();
        slots = slots
            .remove(0)
            .panes
            .into_iter()
            .map(|(id, share)| Slot {
                share,
                ..Slot::one(&id)
            })
            .collect();
    }
    let mut tab_ids = Vec::new();
    let mut stacks = Vec::new();
    for slot in &slots {
        if slot.panes.len() > 1 {
            stacks.push(SplitStack {
                index: JsNumber(tab_ids.len() as f64),
                sizes: slot.panes.iter().map(|pane| JsNumber(pane.1)).collect(),
                extra: Default::default(),
            });
        }
        tab_ids.extend(slot.panes.iter().map(|pane| pane.0.clone()));
    }
    SplitView {
        id: split.id.clone(),
        tab_ids,
        orientation,
        sizes: slots.iter().map(|slot| JsNumber(slot.share)).collect(),
        stacks,
        extra: split.extra.clone(),
    }
}

/// The split with only the panes `keep` says yes to, `None` with fewer than two.
fn keeping(split: &SplitView, mut keep: impl FnMut(&str) -> bool) -> Option<SplitView> {
    let mut slots = slots_of(split);
    for slot in &mut slots {
        slot.panes.retain(|(id, _)| keep(id));
        fill(slot.panes.iter_mut().map(|pane| &mut pane.1).collect());
    }
    slots.retain(|slot| !slot.panes.is_empty());
    let left: usize = slots.iter().map(|slot| slot.panes.len()).sum();
    if left == split.tab_ids.len() {
        return Some(split.clone());
    }
    if left < 2 {
        return None;
    }
    fill(slots.iter_mut().map(|slot| &mut slot.share).collect());
    Some(arrange(split, slots))
}

/// The splits without these tabs; a split left with one pane goes.
pub(crate) fn remove_from_splits(splits: &mut TrackedMap<SplitView>, gone: &HashSet<String>) {
    if splits.is_empty() || gone.is_empty() {
        return;
    }
    let affected: Vec<String> = splits
        .iter()
        .filter(|(_, split)| split.tab_ids.iter().any(|id| gone.contains(id)))
        .map(|(sid, _)| sid.clone())
        .collect();
    for sid in affected {
        let next = splits
            .get(&sid)
            .and_then(|split| keeping(split, |id| !gone.contains(id)));
        match next {
            Some(left) => splits.set(sid, left),
            None => splits.remove_discard(&sid),
        }
    }
}

/// Saved splits less their broken panes: a tab that's gone, of another space, or already in a split.
pub(crate) fn sanitize_splits(
    splits: &IndexMap<String, SplitView>,
    tabs: &IndexMap<String, Tab>,
) -> IndexMap<String, SplitView> {
    let mut next = IndexMap::new();
    let mut used: HashSet<String> = HashSet::new();
    for split in splits.values() {
        let space = split
            .tab_ids
            .first()
            .and_then(|id| tabs.get(id))
            .map(|tab| &tab.space_id);
        // A damaged session can repeat a tab within one split, not just across splits.
        let mut unique = HashSet::new();
        let fixed = keeping(split, |id| {
            tabs.get(id).is_some_and(|tab| Some(&tab.space_id) == space)
                && !used.contains(id)
                && unique.insert(id.to_owned())
        });
        let Some(fixed) = fixed.filter(|v| (2..=MAX_SPLIT_PANES).contains(&v.tab_ids.len())) else {
            continue;
        };
        used.extend(fixed.tab_ids.iter().cloned());
        next.insert(fixed.id.clone(), fixed);
    }
    next
}

impl Browser {
    /// The first split holding the tab.
    pub fn split_of(&self, tab_id: &str) -> Option<&SplitView> {
        self.splits
            .values()
            .find(|v| v.tab_ids.iter().any(|id| id == tab_id))
    }

    /// A split pinned as one row: every pane in the Pinned section, in one folder or none.
    pub fn is_pinned_split(&self, split: &SplitView) -> bool {
        let folder = split
            .tab_ids
            .first()
            .and_then(|id| self.tabs.get(id))
            .and_then(|t| t.folder_id.as_ref());
        split.tab_ids.iter().all(|id| {
            self.tabs
                .get(id)
                .is_some_and(|t| t.is_row() && t.folder_id.as_ref() == folder)
        })
    }

    pub fn pinned_split_of(&self, tab_id: &str) -> Option<&SplitView> {
        self.split_of(tab_id).filter(|v| self.is_pinned_split(v))
    }

    /// The split that goes in and out of the Pinned section whole. An Essential stays a tile, so with one its panes
    /// go alone.
    pub(crate) fn pinnable_split(&self, tab_id: &str) -> Option<&SplitView> {
        self.split_of(tab_id).filter(|v| {
            !v.tab_ids
                .iter()
                .any(|id| self.tabs.get(id).is_some_and(|t| t.pinned))
        })
    }

    pub(crate) fn with_split_panes(&self, ids: &[String]) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for id in ids {
            let panes = self
                .pinnable_split(id)
                .map_or_else(|| vec![id.clone()], |v| v.tab_ids.clone());
            for pane in panes {
                if !out.contains(&pane) {
                    out.push(pane);
                }
            }
        }
        out
    }

    /// Two to four tabs of one list side by side, `orientation` "horizontal" or "vertical".
    pub fn create_split(&mut self, tab_ids: &[String], orientation: &str) -> Option<String> {
        let mut ids: Vec<String> = Vec::new();
        for id in tab_ids {
            if self.tabs.contains_key(id) && !ids.contains(id) {
                ids.push(id.clone());
            }
        }
        if ids.len() < 2 || ids.len() > MAX_SPLIT_PANES {
            return None;
        }
        let first = &self.tabs[&ids[0]];
        let key = self.tab_list_key(first);
        let fits = ids.iter().all(|id| {
            let t = &self.tabs[id];
            t.space_id == first.space_id && self.tab_list_key(t) == key
        });
        if !fits {
            return None;
        }
        remove_from_splits(&mut self.splits, &ids.iter().cloned().collect());
        let split = SplitView {
            id: self.new_id("split"),
            sizes: equal(ids.len()),
            tab_ids: ids.clone(),
            orientation: orientation.to_owned(),
            stacks: Vec::new(),
            extra: Default::default(),
        };
        let id = split.id.clone();
        self.splits.insert(id.clone(), split);
        self.gather(&ids[0].clone(), &ids);
        Some(id)
    }

    /// The members move next to the anchor in its list, and into its group.
    fn gather(&mut self, anchor_id: &str, members: &[String]) {
        let Some(anchor) = self.tabs.get(anchor_id) else {
            return;
        };
        if anchor.pinned {
            return;
        }
        let Some(list) = self.list_of_tab(anchor_id) else {
            return;
        };
        let moving: HashSet<String> = members
            .iter()
            .filter(|id| *id != anchor_id && self.tabs.get(*id).is_some_and(|t| !t.pinned))
            .cloned()
            .collect();
        if moving.is_empty() {
            return;
        }
        let block: Vec<String> = members
            .iter()
            .filter(|id| *id == anchor_id || moving.contains(*id))
            .cloned()
            .collect();
        let mut tab_ids: Vec<String> = list
            .tab_ids
            .into_iter()
            .filter(|id| !moving.contains(id))
            .collect();
        if let Some(at) = tab_ids.iter().position(|id| id == anchor_id) {
            tab_ids.splice(at..=at, block);
        }
        let next = TabList {
            key: list.key,
            tab_ids,
        };
        let group = self.group_of(anchor_id).map(|g| g.id.clone());
        leave_groups(&mut self.groups, &moving);
        if let Some(g) = group.and_then(|id| self.groups.get_mut(&id)) {
            g.tab_ids
                .extend(members.iter().filter(|id| moving.contains(*id)).cloned());
        }
        sync_group_order(&mut self.groups, &next);
        self.set_list(next);
    }

    pub fn separate_split(&mut self, split_id: &str) {
        self.splits.shift_remove(split_id);
    }
}

/// Which side of its anchor a new pane opens on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SplitSide {
    Left,
    #[default]
    Right,
    Top,
    Bottom,
}

/// Why a pane didn't open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaneRefused {
    /// The split has as many panes as it can.
    Max,
    Invalid,
}

/// How `open_split_pane` opens a pane: a tab (else a new one at `url`) beside `anchor_tab_id` (else the shown tab).
#[derive(Clone, Debug, Default)]
pub struct OpenPane {
    pub tab_id: Option<String>,
    pub url: Option<String>,
    pub anchor_tab_id: Option<String>,
    pub side: SplitSide,
    pub background: bool,
    /// A link opened in the new pane: the tab the engine already made for it.
    pub adopt_id: Option<String>,
}

impl Browser {
    fn with_pane(
        existing: Option<&SplitView>,
        anchor_id: &str,
        tab_id: &str,
        side: SplitSide,
    ) -> Option<SplitView> {
        let horizontal = matches!(side, SplitSide::Left | SplitSide::Right);
        let before = matches!(side, SplitSide::Left | SplitSide::Top);
        let Some(existing) = existing else {
            let ids = if before {
                [tab_id, anchor_id]
            } else {
                [anchor_id, tab_id]
            };
            return Some(SplitView {
                // Planning a drag must not consume an ID. Only the committed split gets one.
                id: String::new(),
                tab_ids: ids.iter().map(|s| (*s).to_owned()).collect(),
                orientation: if horizontal { "horizontal" } else { "vertical" }.to_owned(),
                sizes: vec![JsNumber(0.5), JsNumber(0.5)],
                stacks: Vec::new(),
                extra: Default::default(),
            });
        };
        if existing.tab_ids.len() >= MAX_SPLIT_PANES {
            return None;
        }
        let mut slots = slots_of(existing);
        let (k, at) = slots.iter().enumerate().find_map(|(k, slot)| {
            let at = slot.panes.iter().position(|(id, _)| id == anchor_id)?;
            Some((k, at))
        })?;
        let after = usize::from(!before);
        if (existing.orientation == "horizontal") == horizontal {
            slots.insert(k + after, Slot::one(tab_id));
            even(slots.iter_mut().map(|slot| &mut slot.share));
        } else {
            let panes = &mut slots[k].panes;
            panes.insert(at + after, (tab_id.to_owned(), 1.));
            even(panes.iter_mut().map(|pane| &mut pane.1));
        }
        Some(arrange(existing, slots))
    }

    /// Read-only counterpart of opening an existing tab beside an anchor. A pane already in
    /// this split is a swap, never an insertion. A new split has no ID until it is committed.
    pub fn preview_split_pane(
        &self,
        window: &str,
        anchor: &str,
        tab: &str,
        side: SplitSide,
    ) -> Option<SplitView> {
        let w = self.windows.get(window)?;
        let a = self.tabs.get(anchor)?;
        let t = self.tabs.get(tab)?;
        let current = self.split_of(anchor);
        if w.is_small()
            || anchor == tab
            || a.space_id != w.space_id
            || t.space_id != w.space_id
            || self.tab_list_key(t) != self.window_list_key(w)
            || self.shown_elsewhere(tab, window)
            || current.is_some_and(|split| split.tab_ids.iter().any(|id| id == tab))
        {
            return None;
        }
        Self::with_pane(current, anchor, tab, side)
    }

    /// A pane joining a pinned split becomes a row in the anchor's folder.
    fn pinned_along(&mut self, tab_id: &str, anchor_folder: Option<String>) {
        let Some(t) = self.tabs.get_mut(tab_id).filter(|t| !t.pinned) else {
            return;
        };
        t.pinned_url = if t.pinned_page() {
            t.pinned_url.clone()
        } else {
            (!t.url.is_empty()).then(|| t.url.clone())
        };
        t.pinned_row = Some(true);
        t.folder_id = anchor_folder;
    }

    /// Opens a pane beside the anchor: a split of two, or one more pane. The pane's tab and the split.
    pub fn open_split_pane(
        &mut self,
        window_id: &str,
        o: OpenPane,
    ) -> Result<(String, String), PaneRefused> {
        let w = self.windows.get(window_id).ok_or(PaneRefused::Invalid)?;
        let anchor_id = o
            .anchor_tab_id
            .clone()
            .or_else(|| w.active_tab_ids.get(&w.space_id).cloned())
            .ok_or(PaneRefused::Invalid)?;
        let anchor = self
            .tabs
            .get(&anchor_id)
            .filter(|a| a.space_id == w.space_id)
            .cloned()
            .ok_or(PaneRefused::Invalid)?;
        let existing = self.split_of(&anchor.id).cloned();
        if existing
            .as_ref()
            .is_some_and(|v| v.tab_ids.len() >= MAX_SPLIT_PANES)
        {
            return Err(PaneRefused::Max);
        }
        let pinned = existing.as_ref().is_some_and(|v| self.is_pinned_split(v));
        let tab_id = match &o.tab_id {
            Some(id) => {
                if !self
                    .tabs
                    .get(id)
                    .is_some_and(|t| *id != anchor.id && t.space_id == anchor.space_id)
                {
                    return Err(PaneRefused::Invalid);
                }
                remove_from_splits(&mut self.splits, &HashSet::from([id.clone()]));
                id.clone()
            }
            None => self
                .with_new_tab(
                    window_id,
                    &super::NewTab {
                        url: o.url.clone(),
                        adopt_id: o.url.as_ref().and(o.adopt_id.clone()),
                        space_id: Some(anchor.space_id.clone()),
                        opener_id: o.url.as_ref().map(|_| anchor.id.clone()),
                        background: true,
                        ..Default::default()
                    },
                )
                .ok_or(PaneRefused::Invalid)?,
        };
        let current = existing
            .as_ref()
            .and_then(|v| self.splits.get(&v.id))
            .cloned();
        let mut split = Self::with_pane(current.as_ref(), &anchor.id, &tab_id, o.side)
            .ok_or(PaneRefused::Max)?;
        if current.is_none() {
            split.id = self.new_id("split");
        }
        if pinned {
            self.pinned_along(&tab_id, anchor.folder_id.clone());
        }
        let split_id = split.id.clone();
        let members = split.tab_ids.clone();
        self.splits.insert(split_id.clone(), split);
        self.gather(&anchor.id, &members);
        if !o.background {
            self.activate_in(&tab_id, Some(window_id));
        }
        Ok((tab_id, split_id))
    }

    /// The tab leaves its split, listed after the panes left.
    pub fn remove_tab_from_split(&mut self, tab_id: &str) {
        let Some(split) = self.split_of(tab_id).cloned() else {
            return;
        };
        remove_from_splits(&mut self.splits, &HashSet::from([tab_id.to_owned()]));
        let Some(list) = self.list_of_tab(tab_id) else {
            return;
        };
        if !self.splits.contains_key(&split.id) || self.tabs.get(tab_id).is_some_and(|t| t.pinned) {
            return;
        }
        let rest: Vec<&String> = split.tab_ids.iter().filter(|id| *id != tab_id).collect();
        let mut tab_ids: Vec<String> = list.tab_ids.into_iter().filter(|id| id != tab_id).collect();
        let last = rest
            .iter()
            .filter_map(|r| tab_ids.iter().position(|id| id == *r))
            .max()
            .map_or(0, |i| i + 1);
        tab_ids.insert(last, tab_id.to_owned());
        let next = TabList {
            key: list.key,
            tab_ids,
        };
        sync_group_order(&mut self.groups, &next);
        self.set_list(next);
    }

    /// Close just this pane, even in a pinned split. Closing the row itself intentionally
    /// unloads all of its pages, so remove this one from the split before invoking Close.
    pub fn close_pane(&mut self, window: &str, tab: &str) {
        let Some(split) = self.split_of(tab) else {
            return;
        };
        let Some(active) = self.active_tab_id_ref(window, None) else {
            return;
        };
        if !split.tab_ids.iter().any(|id| id == active) {
            return;
        }
        let sibling = split.tab_ids.iter().find(|id| id.as_str() != tab).cloned();
        if active == tab
            && let Some(sibling) = sibling
        {
            self.activate(&sibling, Some(window));
        }
        self.remove_tab_from_split(tab);
        self.close_tab(tab);
    }

    /// New shares for its slots (as many as it has), or for the panes of the stack that starts at a pane.
    pub fn update_split(
        &mut self,
        id: &str,
        sizes: Option<Vec<f64>>,
        stack_sizes: Option<(usize, Vec<f64>)>,
    ) {
        let Some(split) = self.splits.get_mut(id) else {
            return;
        };
        let set = |old: &mut Vec<JsNumber>, new: Vec<f64>| {
            if new.len() == old.len() {
                *old = new.into_iter().map(JsNumber).collect();
            }
        };
        if let Some(sizes) = sizes {
            set(&mut split.sizes, sizes);
        }
        if let Some((index, sizes)) = stack_sizes
            && let Some(stack) = split.stack_at_mut(index)
        {
            set(&mut stack.sizes, sizes);
        }
    }

    /// The panes in reverse order.
    pub fn flip_split(&mut self, split_id: &str) {
        let Some(split) = self.splits.get(split_id) else {
            return;
        };
        let mut slots = slots_of(split);
        slots.reverse();
        let flipped = arrange(split, slots);
        self.splits.insert(split_id.to_owned(), flipped);
    }

    pub fn toggle_split_orientation(&mut self, split_id: &str) {
        if let Some(split) = self.splits.get_mut(split_id) {
            split.orientation = across(&split.orientation).to_owned();
        }
    }

    /// Swaps the pane with its neighbour (1 the next, -1 the one before).
    pub fn move_pane(&mut self, tab_id: &str, delta: isize) {
        let Some(id) = self.split_of(tab_id).map(|v| v.id.clone()) else {
            return;
        };
        let split = &mut self.splits[&id];
        let Some(i) = split.tab_ids.iter().position(|t| t == tab_id) else {
            return;
        };
        let j = i as isize + delta;
        if j >= 0 && (j as usize) < split.tab_ids.len() {
            split.tab_ids.swap(i, j as usize);
        }
    }

    /// Shows the next (1) or previous (-1) pane of the shown split, round it.
    pub fn focus_pane(&mut self, window_id: &str, delta: isize) {
        let Some(active) = self
            .windows
            .get(window_id)
            .and_then(|w| w.active_tab_ids.get(&w.space_id))
            .cloned()
        else {
            return;
        };
        let Some(split) = self.split_of(&active) else {
            return;
        };
        let n = split.tab_ids.len() as isize;
        let i = split.tab_ids.iter().position(|t| *t == active).unwrap_or(0) as isize;
        let next = split.tab_ids[((i + delta + n).rem_euclid(n)) as usize].clone();
        self.activate(&next, Some(window_id));
    }

    /// The layout chosen for every window (Settings › Tabs, setTabLayout): each window's own choice goes.
    pub fn set_tab_layout(&mut self, layout: &str) {
        if layout != "sidebar" && layout != "top" {
            return;
        }
        for w in self.windows.values_mut() {
            w.tab_layout = Some(layout.to_owned());
        }
        self.settings.set("tabLayout", layout);
    }

    /// The tabs in the sidebar or along the top, for the window and as the setting.
    pub fn toggle_tab_layout(&mut self, window_id: &str) {
        let setting = self
            .settings
            .str("tabLayout")
            .unwrap_or("sidebar")
            .to_owned();
        let Some(w) = self.windows.get_mut(window_id) else {
            return;
        };
        let layout = if w.tab_layout.as_deref().unwrap_or(&setting) == "sidebar" {
            "top"
        } else {
            "sidebar"
        };
        w.tab_layout = Some(layout.to_owned());
        self.settings.set("tabLayout", layout);
    }
}
