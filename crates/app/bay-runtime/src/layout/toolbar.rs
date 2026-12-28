//! Which buttons a pane's toolbar has room for and where each goes, in points from the pane's left edge.

/// A button's side, and one's where the pane is too narrow for it.
pub const BUTTON: f32 = 30.;
pub const SMALL_BUTTON: f32 = 24.;

/// The leading buttons: where the first starts, and from one's start to the next's.
const FIRST: f32 = 6.;
const LEADING_GAP: f32 = 5.;
const PITCH: f32 = BUTTON + LEADING_GAP;
/// Between two trailing buttons, and from them to the address.
const GAP: f32 = 2.;
const BEFORE_BUTTONS: f32 = 6.;
/// The trailing buttons, the address and the title to the pane's edge.
const EDGE: f32 = 8.;
const ADDRESS_EDGE: f32 = 12.;

/// The room the site's name gets while there's something left to drop, and the least a field is drawn with.
pub const HOST: f32 = crate::site::address::READABLE;
pub const LEAST_HOST: f32 = 48.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    Leading,
    Trailing,
}

/// What a pane's toolbar is asked to hold.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Toolbar {
    pub width: f32,
    /// The window buttons' room at each end.
    pub window_start: f32,
    pub window_end: f32,
    /// The button that hides the sidebar.
    pub sidebar: Option<End>,
    /// The split's own button: the active pane's.
    pub split: bool,
    /// The address is in the sidebar, so the toolbar holds the page's title.
    pub titled: bool,
    /// How many extension and plugin buttons there are.
    pub extras: usize,
    /// How wide the developer tools are, 0 without them.
    pub tools: f32,
    /// The address's padding and the marks that always stay.
    pub address_fixed: f32,
    /// The address's site buttons, and Site Controls alone, which always stays.
    pub site_actions: f32,
    pub site_controls: f32,
}

/// What fits. A place is where the button starts.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Plan {
    /// The page's title stands where the address does.
    pub titled: bool,
    /// Every button's side.
    pub button: f32,
    pub sidebar: Option<f32>,
    pub back: Option<f32>,
    pub forward: Option<f32>,
    pub reload: Option<f32>,
    /// Where the address, or the title, starts and how wide it is.
    pub address: f32,
    pub address_width: f32,
    /// The address has room for every site button. Without it the field drops what doesn't fit, down to Site Controls.
    pub site_actions: bool,
    pub tools: Option<f32>,
    /// How many extension and plugin buttons are shown, and where the first is.
    pub extras: usize,
    pub extras_at: f32,
    pub split: Option<f32>,
}

/// What an attempt keeps of what's optional.
#[derive(Clone, Copy)]
struct Keep {
    extras: usize,
    tools: bool,
    site_actions: bool,
    forward: bool,
    reload: bool,
    back: bool,
}

/// What fits. The site's name keeps its room: extensions and plugins go first, then the developer tools, the site
/// buttons, Forward and Reload. In a pane too narrow even so Back goes too, and then the title stands in for the
/// address. Site Controls stays with the address, and the active pane's split button always.
pub fn plan(bar: &Toolbar) -> Plan {
    if !bar.titled {
        let mut keep = Keep {
            extras: bar.extras,
            tools: bar.tools > 0.,
            site_actions: true,
            forward: true,
            reload: true,
            back: true,
        };
        loop {
            let plan = place(bar, keep);
            let host = host_room(bar, &plan);
            if host >= HOST {
                return plan;
            }
            if keep.extras > 0 {
                keep.extras -= 1;
            } else if keep.tools {
                keep.tools = false;
            } else if keep.site_actions {
                keep.site_actions = false;
            } else if keep.forward {
                keep.forward = false;
            } else if keep.reload {
                keep.reload = false;
            } else if host >= LEAST_HOST {
                return plan;
            } else if keep.back {
                keep.back = false;
            } else {
                break;
            }
        }
    }
    let plan = title(bar, bar.sidebar, BUTTON);
    if plan.address_width >= LEAST_HOST {
        return plan;
    }
    let bare = title(bar, None, BUTTON);
    if bare.address_width > 0. {
        bare
    } else {
        title(bar, None, SMALL_BUTTON)
    }
}

/// The room for the site's name in the address.
pub fn host_room(bar: &Toolbar, plan: &Plan) -> f32 {
    let buttons = if plan.site_actions {
        bar.site_actions
    } else {
        bar.site_controls
    };
    plan.address_width - bar.address_fixed - buttons
}

/// Puts the trailing buttons in `plan` from the pane's end inward; where the innermost starts, if there's one.
fn trailing(bar: &Toolbar, plan: &mut Plan, sidebar: bool, edge: f32) -> Option<f32> {
    let mut end = bar.width - bar.window_end - edge;
    let mut inner = None;
    let mut put = |width: f32| {
        let at = end - width;
        end = at - GAP;
        inner = Some(at);
        at
    };
    if sidebar {
        plan.sidebar = Some(put(plan.button));
    }
    if bar.split {
        plan.split = Some(put(plan.button));
    }
    if plan.extras > 0 {
        plan.extras_at = put(plan.button * plan.extras as f32);
    }
    if let Some(at) = &mut plan.tools {
        *at = put(bar.tools);
    }
    inner
}

fn place(bar: &Toolbar, keep: Keep) -> Plan {
    let mut plan = Plan {
        button: BUTTON,
        site_actions: keep.site_actions,
        extras: keep.extras,
        tools: keep.tools.then_some(0.),
        ..Plan::default()
    };
    let mut count = 0;
    let mut lead = |shown: bool| {
        shown.then(|| {
            let at = bar.window_start + FIRST + PITCH * count as f32;
            count += 1;
            at
        })
    };
    plan.sidebar = lead(bar.sidebar == Some(End::Leading));
    plan.back = lead(keep.back);
    plan.forward = lead(keep.forward);
    plan.reload = lead(keep.reload);
    let last = plan.reload.or(plan.forward).or(plan.back).or(plan.sidebar);
    plan.address = last.map_or(bar.window_start + EDGE, |at| at + PITCH);
    let inner = trailing(bar, &mut plan, bar.sidebar == Some(End::Trailing), EDGE);
    let end = inner.map_or(bar.width - bar.window_end - ADDRESS_EDGE, |at| {
        at - BEFORE_BUTTONS
    });
    plan.address_width = (end - plan.address).max(0.);
    plan
}

fn title(bar: &Toolbar, sidebar: Option<End>, button: f32) -> Plan {
    let mut plan = Plan {
        titled: true,
        button,
        ..Plan::default()
    };
    if sidebar == Some(End::Leading) {
        plan.sidebar = Some(bar.window_start + FIRST);
    }
    plan.address = match plan.sidebar {
        Some(at) => at + button + BEFORE_BUTTONS,
        None if bar.window_start > 0. => bar.window_start + EDGE / 2.,
        None => ADDRESS_EDGE,
    };
    let edge = if button < BUTTON { GAP } else { EDGE };
    let inner = trailing(bar, &mut plan, sidebar == Some(End::Trailing), edge);
    let end = inner.map_or(bar.width - bar.window_end - EDGE, |at| at - BEFORE_BUTTONS);
    plan.address_width = (end - plan.address).max(0.);
    plan
}

#[cfg(test)]
mod tests {
    use super::*;

    const WARNED: f32 = 28.;
    const CONTROLS: f32 = 27.;
    const ACTIONS: f32 = 75.;

    fn bar(width: f32) -> Toolbar {
        Toolbar {
            width,
            window_start: 0.,
            window_end: 0.,
            sidebar: None,
            split: false,
            titled: false,
            extras: 0,
            tools: 0.,
            address_fixed: 10.,
            site_actions: ACTIONS,
            site_controls: CONTROLS,
        }
    }

    /// Everything drawn, as (start, end), window buttons included.
    fn parts(bar: &Toolbar, plan: &Plan) -> Vec<(f32, f32)> {
        let button = |at: Option<f32>| at.map(|at| (at, at + plan.button));
        let mut parts: Vec<(f32, f32)> = [
            plan.sidebar,
            plan.back,
            plan.forward,
            plan.reload,
            plan.split,
        ]
        .into_iter()
        .filter_map(button)
        .chain(plan.tools.map(|at| (at, at + bar.tools)))
        .collect();
        if plan.extras > 0 {
            let end = plan.extras_at + plan.button * plan.extras as f32;
            parts.push((plan.extras_at, end));
        }
        if plan.address_width > 0. {
            parts.push((plan.address, plan.address + plan.address_width));
        }
        if bar.window_start > 0. {
            parts.push((0., bar.window_start));
        }
        if bar.window_end > 0. {
            parts.push((bar.width - bar.window_end, bar.width));
        }
        parts.sort_by(|a, b| a.0.total_cmp(&b.0));
        parts
    }

    /// Every toolbar the panes of a card can have: the sidebar at either side or hidden, the address in it or not,
    /// one to four panes across, and the window buttons at either end.
    fn every(mut check: impl FnMut(Toolbar)) {
        for width in (160..=1600).step_by(7) {
            for panes in 1..=4 {
                for (first, last) in [(true, panes == 1), (false, false), (false, true)] {
                    for (hidden, right) in
                        [(false, false), (false, true), (true, false), (true, true)]
                    {
                        for (lights, caption) in [(70., 0.), (0., 131.), (0., 0.)] {
                            for bits in 0..16 {
                                for extras in 0..=8 {
                                    let sidebar = if first && !right {
                                        Some(End::Leading)
                                    } else if last && right {
                                        Some(End::Trailing)
                                    } else {
                                        None
                                    };
                                    let shown_there = |side: bool| !hidden && side;
                                    check(Toolbar {
                                        window_start: if first && !shown_there(!right) {
                                            lights
                                        } else {
                                            0.
                                        },
                                        window_end: if last && !shown_there(right) {
                                            caption
                                        } else {
                                            0.
                                        },
                                        sidebar: sidebar.filter(|_| bits & 1 == 0),
                                        titled: bits & 1 != 0,
                                        split: panes > 1 && bits & 2 != 0,
                                        tools: if bits & 4 != 0 { 110. } else { 0. },
                                        address_fixed: if bits & 8 != 0 { WARNED } else { 10. },
                                        extras,
                                        ..bar(width as f32)
                                    });
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn nothing_overlaps_in_any_mix() {
        every(|bar| {
            let plan = plan(&bar);
            let parts = parts(&bar, &plan);
            for pair in parts.windows(2) {
                assert!(pair[0].1 <= pair[1].0, "{bar:?}\n{plan:?}\n{parts:?}");
            }
            assert!(
                parts.iter().all(|p| p.0 >= 0. && p.1 <= bar.width),
                "{bar:?}\n{plan:?}"
            );
        });
    }

    #[test]
    fn the_site_stays_readable_and_the_split_button_stays() {
        every(|bar| {
            let plan = plan(&bar);
            assert_eq!(plan.split.is_some(), bar.split, "{bar:?}\n{plan:?}");
            if !plan.titled {
                assert!(host_room(&bar, &plan) >= LEAST_HOST, "{bar:?}\n{plan:?}");
            } else if !bar.titled {
                // Only the narrowest panes, most of whose bar is something that has to stay.
                let taken = bar.window_start + bar.window_end + bar.address_fixed;
                assert!(bar.width - taken < 200., "{bar:?}\n{plan:?}");
            }
        });
    }

    #[test]
    fn what_is_optional_goes_in_order() {
        every(|bar| {
            let plan = plan(&bar);
            if plan.titled {
                return;
            }
            // What was asked for and whether it's there, the first to go first. Anything there means all after it are.
            let parts = [
                (bar.extras > 0, plan.extras > 0, plan.extras == bar.extras),
                (bar.tools > 0., plan.tools.is_some(), plan.tools.is_some()),
                (true, plan.site_actions, plan.site_actions),
                (true, plan.forward.is_some(), plan.forward.is_some()),
                (true, plan.reload.is_some(), plan.reload.is_some()),
                (true, plan.back.is_some(), plan.back.is_some()),
            ];
            for (i, (_, some, _)) in parts.iter().enumerate() {
                let rest = &parts[i + 1..];
                assert!(
                    !some || rest.iter().all(|(asked, _, all)| !asked || *all),
                    "{bar:?}\n{plan:?}"
                );
            }
            assert!(plan.sidebar.is_some() == bar.sidebar.is_some());
        });
    }

    #[test]
    fn a_wide_pane_shows_everything_in_its_place() {
        let wide = Toolbar {
            sidebar: Some(End::Leading),
            split: true,
            extras: 3,
            tools: 110.,
            ..bar(1000.)
        };
        let plan = plan(&wide);
        assert_eq!(
            [plan.sidebar, plan.back, plan.forward, plan.reload],
            [Some(6.), Some(41.), Some(76.), Some(111.)]
        );
        assert_eq!(plan.address, 146.);
        assert_eq!(plan.split, Some(962.));
        assert_eq!((plan.extras, plan.extras_at), (3, 870.));
        assert_eq!(plan.tools, Some(758.));
        assert_eq!(plan.address + plan.address_width, 752.);
        assert!(plan.site_actions);
    }

    #[test]
    fn narrow_split_keeps_its_keyboard_menu_at_each_interface_scale() {
        for scale in [1., 1.1, 1.25] {
            for titled in [false, true] {
                let pane = Toolbar {
                    split: true,
                    titled,
                    window_start: 70.,
                    address_fixed: WARNED,
                    ..bar(288. / scale)
                };
                let plan = plan(&pane);
                let left = plan.split.unwrap();
                assert!(left >= plan.address + plan.address_width);
                assert!((left + plan.button) * scale <= 288.);
            }
        }
    }

    #[test]
    fn a_narrow_split_keeps_the_site_over_its_buttons() {
        let pane = Toolbar {
            window_start: 70.,
            split: true,
            address_fixed: WARNED,
            ..bar(289.)
        };
        let plan = plan(&pane);
        assert!(!plan.titled && plan.back.is_some() && plan.split.is_some());
        assert!(plan.forward.is_none() && plan.reload.is_none() && !plan.site_actions);
        assert!(host_room(&pane, &plan) >= LEAST_HOST);
    }
}
