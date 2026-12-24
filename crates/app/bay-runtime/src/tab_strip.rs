//! Top-tab geometry (tabStrip/tabStripGroups.ts and window/constants.ts).

pub mod drag;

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

/// Lays out `entries` in a strip `page` wide with New Tab after them. `chip` answers how wide a group's name is.
pub fn lay_out<'a>(
    entries: &'a [StripEntry],
    active: &str,
    page: f64,
    chip: impl Fn(&str) -> f64,
) -> Layout<'a> {
    let mut dock: Vec<&str> = Vec::new();
    let mut blocks: Vec<Block> = Vec::with_capacity(entries.len());
    for entry in entries {
        let (id, tabs, group, split) = match entry {
            StripEntry::Pinned(id) => {
                dock.push(id);
                continue;
            }
            StripEntry::Group { id, collapsed } => {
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
        let home = blocks.iter_mut().rev().find_map(|block| match block {
            Block::Group(home) if home.id == group => Some(home),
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
