//! Top-tab geometry (tabStrip/tabStripGroups.ts and window/constants.ts).

pub mod drag;

/// GroupMember's shown-tab fade is exactly Easing.out(Easing.quad).
pub const TUCK_CURVE: [f64; 4] = [1. / 3., 2. / 3., 2. / 3., 1.];

#[derive(Clone, Copy, Debug)]
pub struct GroupRoom {
    pub chip: f64,
    pub expanded: bool,
    pub shown: bool,
}

/// Tab widths share the room after the dock, group chips, tails and New Tab; half-point edges match the 2x grid.
pub fn tab_width(page: f64, dock: f64, groups: &[GroupRoom], units: usize) -> f64 {
    let mut room = page - dock - 32. - 4.;
    for group in groups {
        let parts = if group.expanded {
            6.5 + 30.25
        } else if group.shown {
            6.5 + 4.5
        } else {
            0.
        };
        room -= 3.5 + 4. + group.chip + parts + 4.;
    }
    let width = if units == 0 {
        173.
    } else {
        room / units as f64 - 4.
    };
    (width.clamp(28., 173.) * 2.).round() / 2.
}

pub fn group_width(chip: f64, widths: &[f64], expanded: bool, shown: Option<usize>) -> f64 {
    if expanded && !widths.is_empty() {
        chip + 6.5 + widths.iter().sum::<f64>() + (widths.len() - 1) as f64 * 4. + 30.25
    } else if let Some(width) = shown.and_then(|i| widths.get(i)) {
        chip + 6.5 + width + 4.5
    } else {
        chip
    }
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

#[cfg(test)]
mod fade_tests {
    use super::*;

    #[test]
    fn shown_member_fades_in_120ms_and_reverses_from_the_displayed_value() {
        let mut fade = crate::motion::Tween::still(0.);
        fade.to(1., 0.12, TUCK_CURVE, 1., 0.);
        let shown = fade.value(1.06);
        assert!((shown - 0.75).abs() < 1e-8);
        fade.to(0., 0.12, TUCK_CURVE, 1.06, 0.);
        assert!((fade.value(1.06) - shown).abs() < 1e-8);
        assert!((fade.value(1.12) - 0.1875).abs() < 1e-8);
        assert!(fade.done(1.1801));
    }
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
mod group_motion_tests {
    use super::*;

    #[test]
    fn settled_resize_is_immediate_but_an_inflight_resize_preserves_the_displayed_width() {
        let mut group = GroupMotion::new(false, None, 100.);
        let resized = group.follow(false, None, 140., 1., false);
        assert_eq!(resized.width, 140.);
        assert!(!resized.moving);
        group.follow(true, None, 300., 2., false);
        let opening = group.follow(true, None, 300., 2.04, false);
        assert!(opening.width > 140. && opening.width < 300.);
        let resized = group.follow(true, None, 360., 2.04, false);
        assert_eq!(resized.width, opening.width);
        assert_eq!(resized.open, opening.open);
        assert!(resized.moving);
        let reversed = group.follow(false, Some("a"), 160., 2.04, false);
        assert_eq!(reversed.width, opening.width);
        assert_eq!(reversed.open, opening.open);
        let settled = group.follow(true, None, 400., 2.05, true);
        assert_eq!(settled.width, 400.);
        assert_eq!(settled.open, 1.);
        assert!(!settled.moving);
    }
}
