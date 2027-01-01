//! TabStrip.tsx stripDrag and tabStripReorder.ts, sampled by the host's frame clock.

use std::collections::{HashMap, HashSet};

use bay_state::Browser;

use super::{GROUP_AFTER, GROUP_BEFORE, GROUP_LEAD, OwnedBlock, OwnedLayout, PINNED, PINNED_GAP};
use crate::motion::{Spring, SpringRun, Tween};

const SLIDE: Spring = Spring {
    stiffness: 8100.,
    damping: 180.,
    mass: 1.,
};
const OUT_CUBIC: [f64; 4] = [1. / 3., 1., 2. / 3., 1.];

/// TabStrip.tsx incomingIndex keeps a foreign drop after pinned groups, with24pt slack below the strip.
pub fn incoming_index(slots: &[(f64, f64, bool)], x: f64, y: f64) -> Option<usize> {
    if !(0. ..=66.).contains(&y) {
        return None;
    }
    let mut index = slots
        .iter()
        .filter(|(left, width, _)| left + width / 2. < x)
        .count();
    while index < slots.len() && slots[index].2 {
        index += 1;
    }
    Some(index)
}

#[derive(Clone, Debug)]
pub struct Slot {
    pub key: String,
    pub left: f64,
    pub width: f64,
    pub margin_left: f64,
    pub margin_right: f64,
}

/// Re-lays out the same slots after a move, retaining each slot's own outer margins.
pub fn offsets(slots: &[Slot], from: usize, to: usize) -> Vec<f64> {
    if slots.is_empty() || from >= slots.len() || to >= slots.len() {
        return vec![0.; slots.len()];
    }
    let gap = slots.get(1).map_or(0., |next| {
        next.left - slots[0].left - slots[0].width - slots[0].margin_right - next.margin_left
    });
    let mut order: Vec<usize> = (0..slots.len()).filter(|i| *i != from).collect();
    order.insert(to, from);
    let mut x = slots[0].left - slots[0].margin_left;
    let mut result = vec![0.; slots.len()];
    for index in order {
        let slot = &slots[index];
        x += slot.margin_left;
        result[index] = x - slot.left;
        x += slot.width + slot.margin_right + gap;
    }
    result
}

#[derive(Clone, Copy, Debug)]
struct Slide {
    run: SpringRun,
    at: f64,
}
impl Slide {
    fn still(value: f64) -> Self {
        Self {
            run: SpringRun::new(SLIDE, value, value, 0.),
            at: 0.,
        }
    }
    fn is_still(&self) -> bool {
        self.run.from == self.run.to && self.run.velocity == 0.
    }
    fn value(&self, now: f64) -> f64 {
        if self.is_still() {
            return self.run.to;
        }
        self.run.value(now - self.at)
    }
    fn done(&self, now: f64) -> bool {
        if self.is_still() {
            return true;
        }
        self.run.done(now - self.at)
    }
    fn to(&mut self, value: f64, now: f64, reduced: bool) {
        if reduced {
            *self = Self::still(value);
            return;
        }
        if self.run.to == value {
            return;
        }
        let (from, velocity) = if self.done(now) {
            (self.run.to, 0.)
        } else {
            self.run.at(now - self.at)
        };
        let mut run = SpringRun::new(SLIDE, from, value, velocity);
        run.rest_displacement = 0.25;
        *self = Self { run, at: now };
    }
}

pub struct Reorder {
    pub slots: Vec<Slot>,
    pub from: usize,
    pub to: usize,
    pub settling: bool,
    pub cancelled: bool,
    index_by_key: HashMap<String, usize>,
    shifts: Vec<Slide>,
    last_room: Option<(usize, bool)>,
    dx: Slide,
    lift: Tween,
    lifted: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub offset: f64,
    pub lift: f64,
    pub raised: bool,
}

fn drop_index_slots(slots: &[Slot], from: usize, dx: f64) -> usize {
    let left = slots[from].left + dx;
    let right = left + slots[from].width;
    slots
        .iter()
        .enumerate()
        .filter(|(i, slot)| {
            if *i < from {
                slot.left + slot.width / 2. < left
            } else {
                *i > from && slot.left + slot.width / 2. < right
            }
        })
        .count()
}

impl Reorder {
    pub fn new(slots: Vec<Slot>, from: usize) -> Self {
        let mut index_by_key = HashMap::with_capacity(slots.len());
        for (index, slot) in slots.iter().enumerate() {
            index_by_key.entry(slot.key.clone()).or_insert(index);
        }
        let shifts = vec![Slide::still(0.); slots.len()];
        Self {
            slots,
            from,
            to: from,
            settling: false,
            cancelled: false,
            index_by_key,
            shifts,
            last_room: None,
            dx: Slide::still(0.),
            lift: Tween::still(0.),
            lifted: false,
        }
    }
    pub fn travel_bounded(
        &mut self,
        dx: f64,
        lifted: bool,
        range: Option<(f64, f64)>,
        now: f64,
        reduced: bool,
    ) {
        if self.settling || self.from >= self.slots.len() {
            return;
        }
        if lifted != self.lifted {
            self.lifted = lifted;
            if reduced {
                self.lift = Tween::still(if lifted { 1. } else { 0. });
            } else {
                self.lift
                    .to(if lifted { 1. } else { 0. }, 0.15, OUT_CUBIC, now, 0.);
            }
        }
        let first = &self.slots[0];
        let last = &self.slots[self.slots.len() - 1];
        let dragged = &self.slots[self.from];
        if !lifted {
            let (min, max) = range.unwrap_or((
                first.left - dragged.left,
                last.left + last.width - dragged.left - dragged.width,
            ));
            self.dx = Slide::still(dx.clamp(min, max));
        }
        self.to = if lifted {
            self.from
        } else {
            drop_index_slots(&self.slots, self.from, dx)
        };
        self.room(self.to, now, reduced);
    }
    fn room(&mut self, to: usize, now: f64, reduced: bool) {
        if self.last_room == Some((to, reduced)) {
            return;
        }
        self.last_room = Some((to, reduced));
        for (index, offset) in offsets(&self.slots, self.from, to).into_iter().enumerate() {
            if index != self.from {
                self.shifts[index].to(offset, now, reduced);
            }
        }
    }
    pub fn release(&mut self, cancel: bool, now: f64, reduced: bool) {
        if self.settling {
            return;
        }
        self.cancelled = cancel || self.lifted;
        if self.cancelled {
            self.to = self.from;
            self.room(self.from, now, reduced);
        }
        self.lifted = false;
        if reduced {
            self.lift = Tween::still(0.);
        } else {
            self.lift.to(0., 0.15, OUT_CUBIC, now, 0.);
        }
        let target = offsets(&self.slots, self.from, self.to)
            .get(self.from)
            .copied()
            .unwrap_or(0.);
        self.dx.to(target, now, reduced);
        self.settling = true;
    }
    pub fn frame(&self, key: &str, now: f64) -> Frame {
        let index = self.index_by_key.get(key).copied();
        match index {
            Some(index) if index == self.from => Frame {
                offset: self.dx.value(now),
                lift: self.lift.value(now),
                raised: true,
            },
            Some(index) => Frame {
                offset: self.shifts[index].value(now),
                lift: 0.,
                raised: false,
            },
            None => Frame {
                offset: 0.,
                lift: 0.,
                raised: false,
            },
        }
    }
    pub fn done(&self, now: f64) -> bool {
        self.settling
            && self.dx.done(now)
            && self.lift.done(now)
            && self.shifts.iter().all(|s| s.done(now))
    }
    pub fn moving(&self, now: f64) -> bool {
        !self.dx.done(now) || !self.lift.done(now) || self.shifts.iter().any(|s| !s.done(now))
    }
}

/// Metadata for a draggable item in the top tab strip.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DragItem {
    pub key: String,
    pub row: String,
    pub ids: Vec<String>,
    pub pinned: bool,
    pub group: Option<String>,
    pub local: bool,
    pub pane: bool,
}

/// A draggable strip item and its window-coordinate bounding box.
#[derive(Clone, Debug, PartialEq)]
pub struct DragEntry {
    pub item: DragItem,
    pub left: f64,
    pub width: f64,
    pub top: f64,
    pub height: f64,
}

/// Derives all draggable entries for one strip row (`"dock"`, `"main"`, or a group id) directly from the cached
/// `OwnedLayout` and the strip's window-coordinate origin, without needing offscreen items to be mounted or probed.
#[allow(clippy::too_many_arguments)]
pub fn row_entries_from_layout(
    b: &Browser,
    layout: &OwnedLayout,
    space: &str,
    row_kind: &str,
    origin_x: f64,
    origin_y: f64,
    strip_height: f64,
    pinned_top_inset: f64,
    pinned_height: f64,
) -> Vec<DragEntry> {
    let row_name = format!("{space}:{row_kind}");
    if row_kind == "dock" {
        let Some(placed) = layout.placed.first() else {
            return Vec::new();
        };
        let OwnedBlock::Dock(ids) = &placed.block else {
            return Vec::new();
        };
        return ids
            .iter()
            .enumerate()
            .map(|(i, id)| DragEntry {
                item: DragItem {
                    key: format!("tabs:{id}"),
                    row: row_name.clone(),
                    ids: vec![id.clone()],
                    pinned: true,
                    group: None,
                    local: false,
                    pane: false,
                },
                left: origin_x + placed.left + i as f64 * (PINNED + PINNED_GAP),
                width: PINNED,
                top: origin_y + pinned_top_inset,
                height: pinned_height,
            })
            .collect();
    }
    if row_kind == "main" {
        let mut out = Vec::with_capacity(layout.placed.len());
        for placed in &layout.placed {
            match &placed.block {
                OwnedBlock::Dock(_) => continue,
                OwnedBlock::Tab(id) => out.push(DragEntry {
                    item: DragItem {
                        key: format!("tabs:{id}"),
                        row: row_name.clone(),
                        ids: vec![id.clone()],
                        pinned: false,
                        group: None,
                        local: false,
                        pane: false,
                    },
                    left: origin_x + placed.left,
                    width: placed.width,
                    top: origin_y,
                    height: strip_height,
                }),
                OwnedBlock::Split(tabs) => out.push(DragEntry {
                    item: DragItem {
                        key: format!("tabs:{}", tabs.join(",")),
                        row: row_name.clone(),
                        ids: tabs.clone(),
                        pinned: false,
                        group: None,
                        local: false,
                        pane: false,
                    },
                    left: origin_x + placed.left,
                    width: placed.width,
                    top: origin_y,
                    height: strip_height,
                }),
                OwnedBlock::Group(group) => {
                    let (ids, pinned) = b
                        .groups
                        .get(&group.id)
                        .map_or((Vec::new(), false), |g| (g.tab_ids.clone(), g.pinned));
                    out.push(DragEntry {
                        item: DragItem {
                            key: format!("group:{}", group.id),
                            row: row_name.clone(),
                            ids,
                            pinned,
                            group: Some(group.id.clone()),
                            local: true,
                            pane: false,
                        },
                        left: origin_x + placed.left,
                        width: placed.width,
                        top: origin_y,
                        height: strip_height,
                    });
                }
            }
        }
        return out;
    }
    let Some(placed) = layout
        .placed
        .iter()
        .find(|p| matches!(&p.block, OwnedBlock::Group(g) if g.id == row_kind))
    else {
        return Vec::new();
    };
    let OwnedBlock::Group(group) = &placed.block else {
        return Vec::new();
    };
    let base = origin_x + placed.left + GROUP_BEFORE + group.chip + GROUP_LEAD;
    let mut out = Vec::with_capacity(if group.collapsed {
        1
    } else {
        group.members.len()
    });
    for (i, member) in group.members.iter().enumerate() {
        if group.collapsed && group.shown != Some(i) {
            continue;
        }
        let left = base + if group.collapsed { 0. } else { member.offset };
        out.push(DragEntry {
            item: DragItem {
                key: format!("tabs:{}", member.tabs.join(",")),
                row: row_name.clone(),
                ids: member.tabs.clone(),
                pinned: false,
                group: Some(group.id.clone()),
                local: false,
                pane: false,
            },
            left,
            width: member.width,
            top: origin_y,
            height: strip_height,
        });
    }
    out
}

/// Converts ordered strip drag entries into `Reorder` slots (preserving group outer margins).
pub fn slots_from_entries(entries: &[DragEntry]) -> Vec<Slot> {
    entries
        .iter()
        .map(|entry| Slot {
            key: entry.item.key.clone(),
            left: entry.left + if entry.item.local { GROUP_BEFORE } else { 0. },
            width: entry.width
                - if entry.item.local {
                    GROUP_BEFORE + GROUP_AFTER
                } else {
                    0.
                },
            margin_left: if entry.item.local { GROUP_BEFORE } else { 0. },
            margin_right: if entry.item.local { GROUP_AFTER } else { 0. },
        })
        .collect()
}

/// The window-coordinate horizontal span `(left, right)` of the strip's dock + main blocks.
pub fn strip_bounds_from_layout(layout: &OwnedLayout, origin_x: f64) -> Option<(f64, f64)> {
    let first = layout.placed.first()?;
    Some((origin_x + first.left, origin_x + layout.total))
}

fn row_matches(row: &str, space: &str, pinned: bool, group_id: Option<&str>) -> bool {
    let Some(rest) = row.strip_prefix(space).and_then(|s| s.strip_prefix(':')) else {
        return false;
    };
    let expected = if pinned {
        "dock"
    } else {
        group_id.unwrap_or("main")
    };
    rest == expected
}

fn space_profile<'a>(b: &'a Browser, space_id: &str) -> Option<&'a str> {
    let s = b.spaces.get(space_id)?;
    Some(
        s.profile_id
            .as_deref()
            .filter(|p| !p.is_empty())
            .unwrap_or(&s.id),
    )
}

fn is_tab_visible(b: &Browser, window_id: &str, tab_id: &str) -> bool {
    let Some(w) = b.windows.get(window_id) else {
        return false;
    };
    let Some(tab) = b.tabs.get(tab_id) else {
        return false;
    };
    let space = w.space_id.as_str();
    if w.is_small() {
        return tab.space_id == space
            && b.tab_lists
                .get(&w.id)
                .is_some_and(|list| list.iter().any(|id| id == tab_id));
    }
    if w.incognito {
        return tab.space_id == space
            && b.tab_lists
                .get(space)
                .is_some_and(|list| list.iter().any(|id| id == tab_id));
    }
    if tab.pinned {
        let shares = if !b.spaces.contains_key(space) {
            tab.space_id == space
        } else {
            space_profile(b, space)
                .zip(space_profile(b, &tab.space_id))
                .is_some_and(|(a, c)| a == c)
                && b.space_order.iter().any(|s| s == &tab.space_id)
        };
        return shares
            && b.tab_lists
                .get(&tab.space_id)
                .is_some_and(|list| list.iter().any(|id| id == tab_id));
    }
    tab.space_id == space
        && b.tab_lists
            .get(space)
            .is_some_and(|list| list.iter().any(|id| id == tab_id))
}

fn visible_tab_set<'a>(b: &'a Browser, window_id: &str) -> HashSet<&'a str> {
    let Some(w) = b.windows.get(window_id) else {
        return HashSet::new();
    };
    let space = w.space_id.as_str();
    if w.is_small() {
        return b
            .tab_lists
            .get(&w.id)
            .into_iter()
            .flatten()
            .filter(|id| b.tabs.get(id.as_str()).is_some_and(|t| t.space_id == space))
            .map(String::as_str)
            .collect();
    }
    if w.incognito {
        return b
            .tab_lists
            .get(space)
            .into_iter()
            .flatten()
            .filter(|id| b.tabs.get(id.as_str()).is_some_and(|t| t.space_id == space))
            .map(String::as_str)
            .collect();
    }
    let space_list = b.tab_lists.get(space).map(Vec::as_slice).unwrap_or(&[]);
    let mut visible = HashSet::with_capacity(space_list.len());
    for id in space_list {
        if b.tabs
            .get(id.as_str())
            .is_some_and(|t| !t.pinned && t.space_id == space)
        {
            visible.insert(id.as_str());
        }
    }
    if !b.spaces.contains_key(space) {
        for id in space_list {
            if b.tabs
                .get(id.as_str())
                .is_some_and(|t| t.pinned && t.space_id == space)
            {
                visible.insert(id.as_str());
            }
        }
    } else if let Some(profile) = space_profile(b, space) {
        for key in &b.space_order {
            if space_profile(b, key) == Some(profile)
                && let Some(list) = b.tab_lists.get(key)
            {
                for id in list {
                    if b.tabs
                        .get(id.as_str())
                        .is_some_and(|t| t.pinned && t.space_id == *key)
                    {
                        visible.insert(id.as_str());
                    }
                }
            }
        }
    }
    visible
}

/// Prunes cached strip drag entries against the current store in O(V + S + G_tabs + E) by borrowing visible tab ids
/// without cloning strings and pre-indexing split and group membership once per revision.
pub fn prune_entries(b: &Browser, window_id: &str, entries: &mut HashMap<String, DragEntry>) {
    if entries.is_empty() {
        return;
    }
    // Fast path for the common case where only a handful of visible split panes are tracked.
    if entries.len() <= 16 && entries.values().all(|e| e.item.pane) {
        if b.splits.is_empty() {
            entries.clear();
            return;
        }
        entries.retain(|_, entry| {
            entry.item.ids.first().is_some_and(|id| {
                b.splits.values().any(|s| s.tab_ids.iter().any(|t| t == id))
                    && is_tab_visible(b, window_id, id)
            })
        });
        return;
    }

    let visible = visible_tab_set(b, window_id);
    let active = b.active_tab_id_ref(window_id, None);
    let space = b
        .windows
        .get(window_id)
        .map(|w| w.space_id.as_str())
        .unwrap_or_default();

    let mut split_of: HashMap<&str, &bay_state::model::SplitView> =
        HashMap::with_capacity(b.splits.len() * 2);
    for split in b.splits.values() {
        for id in &split.tab_ids {
            split_of.entry(id.as_str()).or_insert(split);
        }
    }

    let need_groups = entries.values().any(|e| !e.item.local && !e.item.pane);
    let mut group_of: HashMap<&str, &bay_state::model::TabGroup> = HashMap::new();
    if need_groups {
        for group in b.groups.values() {
            for id in &group.tab_ids {
                group_of.entry(id.as_str()).or_insert(group);
            }
        }
    }

    entries.retain(|_, entry| {
        if !entry
            .item
            .ids
            .iter()
            .any(|id| visible.contains(id.as_str()))
        {
            return false;
        }
        if entry.item.local
            && entry
                .item
                .group
                .as_ref()
                .is_none_or(|id| !b.groups.contains_key(id))
        {
            return false;
        }
        let first_id = entry.item.ids.first().map(String::as_str);
        let split = first_id.and_then(|id| split_of.get(id).copied());
        if entry.item.pane && split.is_none() {
            return false;
        }
        if !entry.item.local
            && !entry.item.pane
            && (entry.item.ids.len() > 1 && split.is_none_or(|s| s.tab_ids != entry.item.ids)
                || entry.item.ids.len() == 1 && split.is_some())
        {
            return false;
        }
        if !entry.item.local && !entry.item.pane {
            let Some(tab) = first_id.and_then(|id| b.tabs.get(id)) else {
                return false;
            };
            let group = group_of.get(tab.id.as_str()).copied();
            let group_id = group.map(|group| group.id.as_str());
            if group_id != entry.item.group.as_deref()
                || tab.pinned != entry.item.pinned
                || !row_matches(&entry.item.row, space, tab.pinned, group_id)
            {
                return false;
            }
            if let Some(group) = group {
                return !group.collapsed
                    || active.is_some_and(|id| entry.item.ids.iter().any(|item_id| item_id == id));
            }
        }
        true
    });
}
