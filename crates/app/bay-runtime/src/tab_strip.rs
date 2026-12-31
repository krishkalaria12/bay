//! Top-tab geometry (tabStrip/tabStripGroups.ts and window/constants.ts).

pub mod drag;

use std::collections::HashMap;
use std::rc::Rc;

use bay_state::store::StripEntry;

/// GroupMember's shown-tab fade is exactly Easing.out(Easing.quad).
pub const TUCK_CURVE: [f64; 4] = [1. / 3., 2. / 3., 2. / 3., 1.];

/// Between two items.
pub const GAP: f64 = 4.;
/// A pinned tab in the dock, the room between two, and between the dock and the first tab.
pub const PINNED: f64 = 34.;
pub const PINNED_GAP: f64 = 2.;
pub const DOCK_GAP: f64 = 4.5;
/// The New Tab button and the room before it, which a strip that scrolls keeps in view.
pub const NEW_TAB: f64 = 30.;
pub const NEW_TAB_GAP: f64 = 4.5;
/// The room outside a group's box, inside it before its first tab, and after its last: with its close button, or with
/// the one tab a collapsed group shows.
pub const GROUP_BEFORE: f64 = 3.5;
pub const GROUP_AFTER: f64 = 4.;
pub const GROUP_LEAD: f64 = 6.5;
const GROUP_TAIL: f64 = 30.25;
const GROUP_TUCKED_TAIL: f64 = 4.5;
const WIDEST: f64 = 173.;
/// A tab's icon and the room it's clicked in.
const NARROWEST: f64 = 28.;

/// Horizontal overscan around the strip viewport when virtualizing blocks and open-group members.
pub const OVERSCAN: f64 = 320.;
/// Rows or open groups with at most this many items render eagerly without virtualization.
pub const VIRTUALIZE_OVER: usize = 40;

/// What a tab has room for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabFit {
    Icon,
    Title,
    /// Its title and the slot at its end, for its close button.
    Full,
}

impl TabFit {
    pub fn of(width: f64) -> Self {
        match width {
            w if w < 60. => Self::Icon,
            w if w < 90. => Self::Title,
            _ => Self::Full,
        }
    }
}

/// A tab or split in a group.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Member<'a> {
    /// The tab's id, or the split's.
    pub id: &'a str,
    pub tabs: &'a [String],
    pub split: bool,
    pub width: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Group<'a> {
    pub id: &'a str,
    pub collapsed: bool,
    /// How wide its name is.
    pub chip: f64,
    pub members: Vec<Member<'a>>,
    /// The member with the active tab, which a collapsed group still shows.
    pub shown: Option<usize>,
}

impl Group<'_> {
    /// Its box's width.
    pub fn width(&self) -> f64 {
        let members = &self.members;
        if !self.collapsed && !members.is_empty() {
            let tabs = members.iter().map(|m| m.width).sum::<f64>();
            self.chip + GROUP_LEAD + tabs + (members.len() - 1) as f64 * GAP + GROUP_TAIL
        } else if let Some(i) = self.shown {
            self.chip + GROUP_LEAD + members[i].width + GROUP_TUCKED_TAIL
        } else {
            self.chip
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Block<'a> {
    Dock(Vec<&'a str>),
    Tab(&'a str),
    Split(&'a [String]),
    Group(Group<'a>),
}

/// A block and where it is in the row.
#[derive(Clone, Debug, PartialEq)]
pub struct Placed<'a> {
    pub left: f64,
    pub width: f64,
    pub block: Block<'a>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target<'a> {
    Tab(&'a str),
    Group(&'a str),
}

impl Target<'_> {
    /// Its key, as the sidebar's rows have.
    pub fn key(&self) -> String {
        match self {
            Self::Tab(id) => format!("t:{id}"),
            Self::Group(id) => format!("g:{id}"),
        }
    }

    pub fn is(&self, key: &str) -> bool {
        let (kind, id) = match self {
            Self::Tab(id) => ("t:", id),
            Self::Group(id) => ("g:", id),
        };
        key.strip_prefix(kind) == Some(*id)
    }
}

/// Somewhere the arrow keys go: a pinned tab, a tab, a group's name or a split's part, and what to scroll to for it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stop<'a> {
    pub target: Target<'a>,
    /// The group it's in.
    pub group: Option<&'a str>,
    pub left: f64,
    pub width: f64,
}

/// The strip's row, worked out before any of it is drawn.
#[derive(Clone, Debug, PartialEq)]
pub struct Layout<'a> {
    pub tab: f64,
    pub placed: Vec<Placed<'a>>,
    pub stops: Vec<Stop<'a>>,
    /// The row's width, without New Tab.
    pub total: f64,
}

impl Layout<'_> {
    /// Whether the row and New Tab fit in `page`, so nothing scrolls.
    pub fn fits(&self, page: f64) -> bool {
        self.total + NEW_TAB_GAP + NEW_TAB <= page
    }

    pub fn stop(&self, key: &str) -> Option<&Stop<'_>> {
        self.stops.iter().find(|stop| stop.target.is(key))
    }
}

/// Owned equivalent of `Member<'a>`, with its precomputed offset inside its group's member strip.
#[derive(Clone, Debug, PartialEq)]
pub struct OwnedMember {
    pub id: String,
    pub tabs: Vec<String>,
    pub split: bool,
    pub width: f64,
    pub offset: f64,
}

/// Owned equivalent of `Group<'a>`, cached across frames.
#[derive(Clone, Debug, PartialEq)]
pub struct OwnedGroup {
    pub id: String,
    pub collapsed: bool,
    pub chip: f64,
    pub members: Vec<OwnedMember>,
    pub shown: Option<usize>,
    pub width: f64,
    pub max_member_width: f64,
}

impl OwnedGroup {
    pub fn width(&self) -> f64 {
        self.width
    }
}

/// Owned equivalent of `Block<'a>`, cached across frames.
#[derive(Clone, Debug, PartialEq)]
pub enum OwnedBlock {
    Dock(Vec<String>),
    Tab(String),
    Split(Vec<String>),
    Group(OwnedGroup),
}

/// Owned equivalent of `Placed<'a>`, cached across frames.
#[derive(Clone, Debug, PartialEq)]
pub struct OwnedPlaced {
    pub left: f64,
    pub width: f64,
    pub block: OwnedBlock,
}

/// Owned equivalent of `Target<'a>`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OwnedTarget {
    Tab(String),
    Group(String),
}

impl OwnedTarget {
    pub fn as_borrowed(&self) -> Target<'_> {
        match self {
            Self::Tab(id) => Target::Tab(id.as_str()),
            Self::Group(id) => Target::Group(id.as_str()),
        }
    }

    pub fn key(&self) -> String {
        self.as_borrowed().key()
    }

    pub fn is(&self, key: &str) -> bool {
        self.as_borrowed().is(key)
    }
}

/// Owned equivalent of `Stop<'a>`.
#[derive(Clone, Debug, PartialEq)]
pub struct OwnedStop {
    pub target: OwnedTarget,
    pub group: Option<String>,
    pub left: f64,
    pub width: f64,
}

/// Owned, cacheable strip layout with O(1) active-stop access.
#[derive(Clone, Debug, PartialEq)]
pub struct OwnedLayout {
    pub tab: f64,
    pub placed: Vec<OwnedPlaced>,
    pub stops: Vec<OwnedStop>,
    pub active_stop: Option<usize>,
    pub total: f64,
}

impl OwnedLayout {
    pub fn fits(&self, page: f64) -> bool {
        self.total + NEW_TAB_GAP + NEW_TAB <= page
    }

    pub fn stop(&self, key: &str) -> Option<&OwnedStop> {
        self.stops.iter().find(|stop| stop.target.is(key))
    }

    pub fn active_stop(&self) -> Option<&OwnedStop> {
        self.active_stop.and_then(|i| self.stops.get(i))
    }

    /// The `placed` index owning a strip drag item (`tabs:...`, `group:...`, or `pane:...`).
    pub fn placed_index_for(
        &self,
        key: &str,
        group: Option<&str>,
        pinned: bool,
        pane: bool,
        ids: &[String],
    ) -> Option<usize> {
        if pinned {
            return self
                .placed
                .first()
                .filter(|p| matches!(p.block, OwnedBlock::Dock(_)))
                .map(|_| 0);
        }
        if let Some(group_id) = group {
            return self
                .placed
                .iter()
                .position(|p| matches!(&p.block, OwnedBlock::Group(g) if g.id == group_id));
        }
        if pane {
            let pane_id = ids.first().map(String::as_str)?;
            return self.placed.iter().position(|p| match &p.block {
                OwnedBlock::Split(tabs) => tabs.iter().any(|id| id == pane_id),
                OwnedBlock::Group(g) => g
                    .members
                    .iter()
                    .any(|m| m.split && m.tabs.iter().any(|id| id == pane_id)),
                _ => false,
            });
        }
        if let Some(group_id) = key.strip_prefix("group:") {
            return self
                .placed
                .iter()
                .position(|p| matches!(&p.block, OwnedBlock::Group(g) if g.id == group_id));
        }
        let first_id = ids.first().map(String::as_str)?;
        self.placed.iter().position(|p| match &p.block {
            OwnedBlock::Tab(id) => id == first_id,
            OwnedBlock::Split(tabs) => tabs.first().map(String::as_str) == Some(first_id),
            _ => false,
        })
    }
}

/// One emitted slot in a virtualized top strip row: either a block to render or a spacer preserving exact layout width.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum StripSlot {
    Block(usize),
    Spacer(f64),
}

/// Plans which blocks of `placed` to build for a viewport `[scrolled, scrolled + page_width]` (plus `OVERSCAN`),
/// always keeping `keep_index` (e.g. an actively pressed/dragged block) mounted with pixel-exact spacers.
pub fn plan_row_items(
    placed: &[OwnedPlaced],
    total: f64,
    page_width: f64,
    scrolled: f64,
    keep_index: Option<usize>,
) -> Vec<StripSlot> {
    let count = placed.len();
    if count == 0 {
        return Vec::new();
    }
    if count <= VIRTUALIZE_OVER {
        return (0..count).map(StripSlot::Block).collect();
    }
    let start = scrolled - OVERSCAN;
    let end = scrolled + page_width.max(1200.) + OVERSCAN;
    let first = placed.partition_point(|p| p.left + p.width < start);
    let end_idx = first + placed[first..].partition_point(|p| p.left <= end);
    let keep = keep_index.filter(|&k| k < count);

    let mut indices = Vec::with_capacity(end_idx - first + 1);
    if let Some(k) = keep
        && k < first
    {
        indices.push(k);
    }
    indices.extend(first..end_idx);
    if let Some(k) = keep
        && k >= end_idx
    {
        indices.push(k);
    }

    if indices.is_empty() {
        return if total > 0. {
            vec![StripSlot::Spacer(total)]
        } else {
            Vec::new()
        };
    }

    let mut slots = Vec::with_capacity(indices.len() + 3);
    if indices[0] > 0 {
        slots.push(StripSlot::Spacer((placed[indices[0]].left - GAP).max(0.)));
    }
    for pair in indices.windows(2) {
        let (prev, next) = (pair[0], pair[1]);
        slots.push(StripSlot::Block(prev));
        if next > prev + 1 {
            slots.push(StripSlot::Spacer(
                (placed[next].left - placed[prev + 1].left - GAP).max(0.),
            ));
        }
    }
    let last = *indices.last().unwrap();
    slots.push(StripSlot::Block(last));
    if last + 1 < count {
        slots.push(StripSlot::Spacer((total - placed[last + 1].left).max(0.)));
    }
    slots
}

/// Plans which member indices inside a `Block::Group` should be rendered for the current viewport and animation state.
/// Returned indices are sorted and deduplicated.
#[allow(clippy::too_many_arguments)]
pub fn visible_group_members(
    group: &OwnedGroup,
    group_left: f64,
    open: f64,
    collapsed: bool,
    moving: bool,
    page_width: f64,
    scrolled: f64,
    keep_indices: &[usize],
) -> Vec<usize> {
    let count = group.members.len();
    if count == 0 {
        return Vec::new();
    }
    let skip_hidden = collapsed && !moving && open < 0.001;
    if skip_hidden {
        let mut out: Vec<usize> = keep_indices
            .iter()
            .copied()
            .filter(|&i| i < count)
            .collect();
        out.sort_unstable();
        out.dedup();
        return out;
    }
    if count <= VIRTUALIZE_OVER {
        return (0..count).collect();
    }
    let start = scrolled - OVERSCAN;
    let end = scrolled + page_width.max(1200.) + OVERSCAN;
    let base = group_left + GROUP_BEFORE + group.chip + GROUP_LEAD;
    let max_w = group.max_member_width;
    let open = open.max(0.);
    let cand_first = group
        .members
        .partition_point(|m| base + m.offset * open + max_w < start);
    let cand_end =
        cand_first + group.members[cand_first..].partition_point(|m| base + m.offset * open <= end);

    let mut out = Vec::with_capacity(cand_end - cand_first + keep_indices.len());
    for (i, member) in group.members[cand_first..cand_end].iter().enumerate() {
        let idx = cand_first + i;
        let m_left = base + member.offset * open;
        if m_left + member.width >= start && m_left <= end {
            out.push(idx);
        }
    }
    for &idx in keep_indices {
        if idx < count && !out.contains(&idx) {
            out.push(idx);
        }
    }
    out.sort_unstable();
    out
}

/// Lays out `entries` into an owned, cacheable `OwnedLayout`.
pub fn lay_out_owned(
    entries: &[StripEntry],
    active: &str,
    page: f64,
    chip: impl Fn(&str) -> f64,
) -> OwnedLayout {
    let layout = lay_out(entries, active, page, chip);
    let placed = layout
        .placed
        .into_iter()
        .map(|p| {
            let block = match p.block {
                Block::Dock(ids) => OwnedBlock::Dock(ids.into_iter().map(str::to_owned).collect()),
                Block::Tab(id) => OwnedBlock::Tab(id.to_owned()),
                Block::Split(tabs) => OwnedBlock::Split(tabs.to_vec()),
                Block::Group(group) => {
                    let width = group.width();
                    let mut offset = 0.;
                    let mut max_member_width = 0_f64;
                    let members = group
                        .members
                        .into_iter()
                        .map(|m| {
                            let member_offset = offset;
                            offset += m.width + GAP;
                            max_member_width = max_member_width.max(m.width);
                            OwnedMember {
                                id: m.id.to_owned(),
                                tabs: m.tabs.to_vec(),
                                split: m.split,
                                width: m.width,
                                offset: member_offset,
                            }
                        })
                        .collect();
                    OwnedBlock::Group(OwnedGroup {
                        id: group.id.to_owned(),
                        collapsed: group.collapsed,
                        chip: group.chip,
                        members,
                        shown: group.shown,
                        width,
                        max_member_width,
                    })
                }
            };
            OwnedPlaced {
                left: p.left,
                width: p.width,
                block,
            }
        })
        .collect();
    let mut active_stop = None;
    let stops = layout
        .stops
        .into_iter()
        .enumerate()
        .map(|(i, s)| {
            if active_stop.is_none() && s.target == Target::Tab(active) {
                active_stop = Some(i);
            }
            let target = match s.target {
                Target::Tab(id) => OwnedTarget::Tab(id.to_owned()),
                Target::Group(id) => OwnedTarget::Group(id.to_owned()),
            };
            OwnedStop {
                target,
                group: s.group.map(str::to_owned),
                left: s.left,
                width: s.width,
            }
        })
        .collect();
    OwnedLayout {
        tab: layout.tab,
        placed,
        stops,
        active_stop,
        total: layout.total,
    }
}

/// Inputs that invalidate a cached strip's `StripEntry` list and group chip measurements.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LayoutMetrics {
    pub rev: u64,
    pub active: String,
    pub scale_bits: u32,
    pub rem_bits: u32,
    pub font_family: String,
}

struct CachedStrip {
    metrics: LayoutMetrics,
    entries: Vec<StripEntry>,
    chips: HashMap<String, f64>,
    page_width_bits: u64,
    layout: Rc<OwnedLayout>,
}

/// Per-(window, space) cache of strip entries, group chip widths, and `OwnedLayout`.
///
/// - Steady frames (scroll, hover, drag, animation): O(1) hit (`Rc::clone`).
/// - Window resize (`page_width` changes with same `metrics`): reuses cached `entries` and `chips`, re-runs `lay_out_owned`.
/// - Store/font change (`metrics` changes): rebuilds entries, chip widths, and layout.
#[derive(Default)]
pub struct StripLayoutCache {
    entries: HashMap<(String, String), CachedStrip>,
}

impl StripLayoutCache {
    const KEPT: usize = 32;

    pub fn get_or_build(
        &mut self,
        window_id: &str,
        space_id: &str,
        metrics: LayoutMetrics,
        page_width: f64,
        build_entries: impl FnOnce() -> Vec<StripEntry>,
        mut measure_chip: impl FnMut(&str) -> f64,
    ) -> Rc<OwnedLayout> {
        let page_width_bits = page_width.to_bits();
        let key = (window_id.to_owned(), space_id.to_owned());
        if let Some(cached) = self.entries.get_mut(&key)
            && cached.metrics == metrics
        {
            if cached.page_width_bits != page_width_bits {
                let chips = &cached.chips;
                cached.layout = Rc::new(lay_out_owned(
                    &cached.entries,
                    &cached.metrics.active,
                    page_width,
                    |id| chips.get(id).copied().unwrap_or(0.),
                ));
                cached.page_width_bits = page_width_bits;
            }
            return Rc::clone(&cached.layout);
        }

        let entries = build_entries();
        let mut chips = HashMap::new();
        for item in &entries {
            if let StripEntry::Group { id, .. } = item {
                chips.insert(id.clone(), measure_chip(id));
            }
        }
        let layout = Rc::new(lay_out_owned(&entries, &metrics.active, page_width, |id| {
            chips.get(id).copied().unwrap_or(0.)
        }));
        if self.entries.len() >= Self::KEPT && !self.entries.contains_key(&key) {
            self.entries.clear();
        }
        self.entries.insert(
            key,
            CachedStrip {
                metrics,
                entries,
                chips,
                page_width_bits,
                layout: Rc::clone(&layout),
            },
        );
        layout
    }

    pub fn retain_windows(&mut self, keep: impl Fn(&str) -> bool) {
        self.entries.retain(|(w, _), _| keep(w));
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Lays out `entries` in a strip `page` wide with New Tab after them. `chip` answers how wide a group's name is.
pub fn lay_out<'a>(
    entries: &'a [StripEntry],
    active: &str,
    page: f64,
    chip: impl Fn(&str) -> f64,
) -> Layout<'a> {
    let mut dock: Vec<&str> = Vec::new();
    let mut blocks: Vec<Block> = Vec::with_capacity(entries.len());
    let mut group_blocks: HashMap<&str, usize> = HashMap::new();
    for entry in entries {
        let (id, tabs, group, split) = match entry {
            StripEntry::Pinned(id) => {
                dock.push(id);
                continue;
            }
            StripEntry::Group { id, collapsed } => {
                group_blocks.insert(id.as_str(), blocks.len());
                blocks.push(Block::Group(Group {
                    id,
                    collapsed: *collapsed,
                    chip: chip(id),
                    members: Vec::new(),
                    shown: None,
                }));
                continue;
            }
            StripEntry::Tab { id, group } => (id, std::slice::from_ref(id), group, false),
            StripEntry::Split { id, tab_ids, group } => (id, tab_ids.as_slice(), group, true),
        };
        let Some(group) = group else {
            blocks.push(if split {
                Block::Split(tabs)
            } else {
                Block::Tab(id)
            });
            continue;
        };
        // A group's members follow it, whatever else is between them.
        let home = group_blocks
            .get(group.as_str())
            .and_then(|&index| match &mut blocks[index] {
                Block::Group(home) => Some(home),
                _ => None,
            });
        if let Some(home) = home {
            if tabs.iter().any(|tab| tab == active) {
                home.shown = Some(home.members.len());
            }
            home.members.push(Member {
                id,
                tabs,
                split,
                width: 0.,
            });
        }
    }

    let dock_width = if dock.is_empty() {
        0.
    } else {
        dock.len() as f64 * (PINNED + PINNED_GAP) - PINNED_GAP + DOCK_GAP
    };
    let tab = tab_width(page - dock_width, &blocks);
    let mut placed = Vec::with_capacity(blocks.len() + 1);
    let mut stops = Vec::with_capacity(entries.len() + 1);
    if !dock.is_empty() {
        stops.extend(dock.iter().enumerate().map(|(i, id)| Stop {
            target: Target::Tab(id),
            group: None,
            left: i as f64 * (PINNED + PINNED_GAP),
            width: PINNED,
        }));
        placed.push(Placed {
            left: 0.,
            width: dock_width - DOCK_GAP,
            block: Block::Dock(dock),
        });
    }
    let mut left = dock_width;
    let mut total = (dock_width - DOCK_GAP).max(0.);
    for mut block in blocks {
        let width = match &mut block {
            Block::Dock(_) => continue,
            Block::Tab(id) => {
                stops.push(Stop {
                    target: Target::Tab(id),
                    group: None,
                    left,
                    width: tab,
                });
                tab
            }
            Block::Split(tabs) => {
                let width = tab * units(tabs);
                stops.extend(tabs.iter().map(|id| Stop {
                    target: Target::Tab(id),
                    group: None,
                    left,
                    width,
                }));
                width
            }
            Block::Group(group) => {
                for member in &mut group.members {
                    member.width = tab * units(member.tabs);
                }
                let box_left = left + GROUP_BEFORE;
                stops.push(Stop {
                    target: Target::Group(group.id),
                    group: None,
                    left: box_left,
                    width: group.chip,
                });
                let mut at = box_left + group.chip + GROUP_LEAD;
                for (i, member) in group.members.iter().enumerate() {
                    if group.collapsed && group.shown != Some(i) {
                        continue;
                    }
                    stops.extend(member.tabs.iter().map(|id| Stop {
                        target: Target::Tab(id),
                        group: Some(group.id),
                        left: at,
                        width: member.width,
                    }));
                    at += member.width + GAP;
                }
                GROUP_BEFORE + group.width() + GROUP_AFTER
            }
        };
        placed.push(Placed { left, width, block });
        total = left + width;
        left = total + GAP;
    }
    Layout {
        tab,
        placed,
        stops,
        total,
    }
}

/// How many tabs' room a tab or split takes: a split is as wide as two.
fn units(tabs: &[String]) -> f64 {
    tabs.len().min(2) as f64
}

/// One tab's width: they share evenly what the groups' own parts and New Tab leave of `page`, on half points.
fn tab_width(page: f64, blocks: &[Block]) -> f64 {
    let mut room = page - NEW_TAB_GAP - NEW_TAB;
    let mut count = 0.;
    for block in blocks {
        count += match block {
            Block::Dock(_) => 0.,
            Block::Tab(_) => 1.,
            Block::Split(tabs) => units(tabs),
            Block::Group(group) => {
                room -= GROUP_BEFORE + group.chip + GROUP_AFTER + GAP;
                if group.collapsed {
                    group.shown.map_or(0., |i| {
                        room -= GROUP_LEAD + GROUP_TUCKED_TAIL;
                        units(group.members[i].tabs)
                    })
                } else {
                    room -= GROUP_LEAD + GROUP_TAIL;
                    group.members.iter().map(|m| units(m.tabs)).sum()
                }
            }
        };
    }
    if count == 0. {
        return WIDEST;
    }
    let width = (room / count - GAP).clamp(NARROWEST, WIDEST);
    (width * 2.).floor() / 2.
}

/// The scroll that brings `left` to `left + width` into a view of a row `total` wide, going no further than it has to.
pub fn reveal(scroll: f64, view: f64, total: f64, left: f64, width: f64) -> f64 {
    let to = if left < scroll || width > view {
        left
    } else {
        scroll.max(left + width - view)
    };
    to.clamp(0., (total - view).max(0.))
}

/// The room for the space's name at the strip's end: its own `width`, less where the strip is short of `room`.
pub fn name_width(width: f64, room: f64) -> f64 {
    width.min(140.).min((room * 0.2).max(44.))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Back,
    On,
    First,
    Last,
}

/// Where an arrow key goes from `at`, stopping at either end.
pub fn step<'a>(stops: &[Stop<'a>], at: &str, step: Step) -> Option<Target<'a>> {
    let last = stops.len().checked_sub(1)?;
    let at = stops.iter().position(|stop| stop.target.is(at));
    let to = match (step, at) {
        (Step::First, _) | (_, None) => 0,
        (Step::Last, _) => last,
        (Step::Back, Some(i)) => i.saturating_sub(1),
        (Step::On, Some(i)) => (i + 1).min(last),
    };
    Some(stops[to].target)
}

/// Where the keyboard goes when `closing` does: what follows it, else what's before it.
pub fn after_closing<'a>(stops: &[Stop<'a>], closing: Target) -> Option<Target<'a>> {
    let at = stops.iter().position(|stop| stop.target == closing)?;
    let stays = |stop: &&Stop| {
        stop.target != closing
            && !matches!(closing, Target::Group(group) if stop.group == Some(group))
    };
    stops[at..]
        .iter()
        .find(stays)
        .or_else(|| stops[..at].iter().rev().find(stays))
        .map(|stop| stop.target)
}

/// A dragged leading/trailing edge crossing a neighbour's centre trades their places.
pub fn drop_index(lefts: &[f64], widths: &[f64], from: usize, dx: f64) -> usize {
    let left = lefts[from] + dx;
    let right = left + widths[from];
    lefts
        .iter()
        .zip(widths)
        .enumerate()
        .filter(|(i, (x, width))| {
            if *i < from {
                **x + **width / 2. < left
            } else {
                *i > from && **x + **width / 2. < right
            }
        })
        .count()
}

/// The tab a collapsed group's shown member hands the window back to (tabStripGroups.ts tuckTarget): the most recently
/// active tab outside the group.
pub fn tuck_target(
    b: &bay_state::Browser,
    window: &str,
    space: Option<&str>,
    group: &str,
) -> Option<String> {
    let members = b.groups.get(group).map(|g| g.tab_ids.as_slice())?;
    b.view_tab_ids(window, space)
        .into_iter()
        .filter(|id| !members.contains(id))
        .filter_map(|id| b.tabs.get(&id).map(|t| (id, t.last_active_at.0)))
        .fold(None, |best: Option<(String, f64)>, (id, at)| match best {
            Some((_, b)) if b >= at => best,
            _ => Some((id, at)),
        })
        .map(|(id, _)| id)
}

/// Group width and member positions (TabStrip.tsx GroupBlock). Resizing a settled group is immediate;
/// an expansion, collapse or shown-member change springs, and a width change during that spring retargets it.
pub struct GroupMotion {
    expanded: bool,
    shown: Option<String>,
    open: crate::motion::Animated,
    width: crate::motion::Animated,
}

#[derive(Clone, Copy, Debug)]
pub struct GroupFrame {
    pub open: f64,
    pub width: f64,
    pub moving: bool,
}

impl GroupMotion {
    pub fn new(expanded: bool, shown: Option<&str>, width: f64) -> Self {
        Self {
            expanded,
            shown: shown.map(str::to_owned),
            open: crate::motion::Animated::at_rest(if expanded { 1. } else { 0. }),
            width: crate::motion::Animated::at_rest(width),
        }
    }

    pub fn moving(&self, now: f64) -> bool {
        self.open.moving(now) || self.width.moving(now)
    }

    pub fn follow(
        &mut self,
        expanded: bool,
        shown: Option<&str>,
        width: f64,
        now: f64,
        reduced: bool,
    ) -> GroupFrame {
        let changed = expanded != self.expanded || self.shown.as_deref() != shown;
        let spring = crate::motion::Spring::response(0.3, 0.82);
        if reduced {
            self.open.set(if expanded { 1. } else { 0. });
            self.width.set(width);
        } else if changed {
            self.open
                .spring_to(if expanded { 1. } else { 0. }, spring, now);
            self.width.spring_to(width, spring, now);
        } else if self.moving(now) {
            self.width.spring_to(width, spring, now);
        } else {
            self.width.set(width);
        }
        if changed {
            self.expanded = expanded;
            self.shown = shown.map(str::to_owned);
        }
        GroupFrame {
            open: self.open.value(now),
            width: self.width.value(now),
            moving: self.moving(now),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab(id: &str) -> StripEntry {
        StripEntry::Tab {
            id: id.into(),
            group: None,
        }
    }

    fn pinned(count: usize) -> impl Iterator<Item = StripEntry> {
        (0..count).map(|i| StripEntry::Pinned(format!("p{i}")))
    }

    fn grouped(collapsed: bool) -> Vec<StripEntry> {
        let member = |id: &str| StripEntry::Tab {
            id: id.into(),
            group: Some("g".into()),
        };
        vec![
            tab("a"),
            StripEntry::Group {
                id: "g".into(),
                collapsed,
            },
            member("b"),
            member("c"),
            tab("d"),
        ]
    }

    fn keys(layout: &Layout) -> Vec<String> {
        layout.stops.iter().map(|stop| stop.target.key()).collect()
    }

    #[test]
    fn tabs_share_the_room_evenly_before_anything_scrolls() {
        let page = 1080.;
        for count in 1..=32 {
            let entries: Vec<_> = (0..count).map(|i| tab(&format!("t{i}"))).collect();
            let layout = lay_out(&entries, "t0", page, |_| 0.);
            assert!(layout.fits(page), "{count} tabs of {}", layout.tab);
            // What's left over is under half a point a tab, unless they're as wide as they get.
            let spare = page - layout.total - NEW_TAB - NEW_TAB_GAP;
            assert!(layout.tab == WIDEST || spare <= GAP + count as f64 / 2.);
        }
        let entries: Vec<_> = (0..40).map(|i| tab(&format!("t{i}"))).collect();
        let layout = lay_out(&entries, "t0", page, |_| 0.);
        assert_eq!(layout.tab, NARROWEST);
        assert!(!layout.fits(page));
    }

    #[test]
    fn ten_tabs_beside_a_dock_and_a_group_show_their_titles() {
        let mut entries: Vec<_> = pinned(4).collect();
        entries.extend(grouped(false));
        entries.extend((0..6).map(|i| tab(&format!("t{i}"))));
        let layout = lay_out(&entries, "a", 1071., |_| 83.);
        assert_eq!(TabFit::of(layout.tab), TabFit::Title);
        assert!(layout.fits(1071.));
    }

    #[test]
    fn a_layout_places_groups_and_splits_where_they_are_drawn() {
        let mut entries: Vec<_> = pinned(1).collect();
        entries.extend(grouped(false));
        entries.push(StripEntry::Split {
            id: "s".into(),
            tab_ids: vec!["x".into(), "y".into(), "z".into()],
            group: None,
        });
        let layout = lay_out(&entries, "c", 5000., |_| 80.);
        assert_eq!(
            keys(&layout),
            [
                "t:p0", "t:a", "g:g", "t:b", "t:c", "t:d", "t:x", "t:y", "t:z"
            ]
        );
        let a = PINNED + DOCK_GAP;
        let group = a + WIDEST + GAP;
        let c = group + GROUP_BEFORE + 80. + GROUP_LEAD + WIDEST + GAP;
        assert_eq!(layout.stop("t:a").unwrap().left, a);
        assert_eq!(layout.stop("t:c").unwrap().left, c);
        let split = layout.placed.last().unwrap();
        assert_eq!(split.width, WIDEST * 2.);
        assert_eq!(layout.total, split.left + split.width);
        let d = layout.stop("t:d").unwrap().left;
        assert_eq!(d, c + WIDEST + GROUP_TAIL + GROUP_AFTER + GAP);
    }

    #[test]
    fn a_collapsed_group_stops_at_its_name_and_its_active_tab() {
        let entries = grouped(true);
        let layout = lay_out(&entries, "c", 900., |_| 80.);
        assert_eq!(keys(&layout), ["t:a", "g:g", "t:c", "t:d"]);
        let layout = lay_out(&entries, "a", 900., |_| 80.);
        assert_eq!(keys(&layout), ["t:a", "g:g", "t:d"]);
        assert!(layout.fits(900.));
    }

    #[test]
    fn reveal_moves_only_as_far_as_it_has_to() {
        assert_eq!(reveal(0., 100., 500., 20., 30.), 0.);
        assert_eq!(reveal(0., 100., 500., 180., 30.), 110.);
        assert_eq!(reveal(300., 100., 500., 180., 30.), 180.);
        // Wider than the view: its start shows.
        assert_eq!(reveal(0., 100., 500., 180., 160.), 180.);
        // Past the end, or with nothing to scroll.
        assert_eq!(reveal(450., 100., 500., 460., 30.), 400.);
        assert_eq!(reveal(40., 600., 500., 60., 30.), 0.);
    }

    #[test]
    fn the_active_tab_shows_at_every_width() {
        let mut entries: Vec<_> = pinned(4).collect();
        entries.extend((0..30).map(|i| tab(&format!("t{i}"))));
        for page in [170., 270., 550., 1071.] {
            for active in ["p0", "t0", "t11", "t29"] {
                let layout = lay_out(&entries, active, page, |_| 0.);
                let stop = layout.stop(&format!("t:{active}")).unwrap();
                let view = page - NEW_TAB - NEW_TAB_GAP;
                let at = reveal(200., view, layout.total, stop.left, stop.width);
                assert!(at <= stop.left && stop.left + stop.width <= at + view);
            }
        }
    }

    #[test]
    fn a_short_strip_shortens_the_spaces_name() {
        assert_eq!(name_width(73., 1194.), 73.);
        assert_eq!(name_width(300., 1194.), 140.);
        assert_eq!(name_width(73., 294.), 294. * 0.2);
        assert_eq!(name_width(73., 100.), 44.);
    }

    #[test]
    fn arrows_stop_at_either_end() {
        let entries = grouped(false);
        let layout = lay_out(&entries, "a", 900., |_| 80.);
        let go = |at, by| step(&layout.stops, at, by).unwrap().key();
        assert_eq!(go("t:a", Step::On), "g:g");
        assert_eq!(go("t:a", Step::Back), "t:a");
        assert_eq!(go("t:d", Step::On), "t:d");
        assert_eq!(go("t:b", Step::Last), "t:d");
        assert_eq!(go("t:b", Step::First), "t:a");
        assert_eq!(go("t:gone", Step::On), "t:a");
        assert_eq!(step(&[], "t:a", Step::On), None);
    }

    #[test]
    fn closing_moves_on_to_what_stays() {
        let entries = grouped(false);
        let layout = lay_out(&entries, "a", 900., |_| 80.);
        let next = |closing| after_closing(&layout.stops, closing).map(|to| to.key());
        assert_eq!(next(Target::Tab("a")).as_deref(), Some("g:g"));
        assert_eq!(next(Target::Group("g")).as_deref(), Some("t:d"));
        assert_eq!(next(Target::Tab("d")).as_deref(), Some("t:c"));
        let only = [tab("a")];
        let layout = lay_out(&only, "a", 900., |_| 0.);
        assert_eq!(after_closing(&layout.stops, Target::Tab("a")), None);
    }
}
