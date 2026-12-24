//! Where a split's panes and dividers go in the page card (components/window/geometry.ts splitGeometry, resize).

pub mod drop;
pub mod toolbar;

use bay_state::Browser;
use bay_state::model::SplitView;
use bay_state::store::slots_of;

/// The gap between panes, and the narrowest a pane gets by dragging (window/constants.ts).
pub const PANE_GAP: f64 = 7.;
pub const MIN_PANE: f64 = 220.;
/// How far an arrow key moves a divider, and with Shift.
pub const DIVIDER_STEP: f64 = 16.;
pub const DIVIDER_LEAP: f64 = 80.;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// A divider between two panes: between the split's slots `index` and `index + 1` (`Root`), or the stacked pair's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DividerKind {
    Root(usize),
    Stack,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Divider {
    pub kind: DividerKind,
    pub rect: Rect,
    /// A vertical bar (panes side by side), dragged left and right.
    pub vertical: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SplitGeometry {
    /// Each pane's tab and place, in the split's order.
    pub panes: Vec<(String, Rect)>,
    pub dividers: Vec<Divider>,
}

/// `total` cut into `sizes`' shares, `gap` apart: each part's start and size.
fn cut(total: f64, sizes: &[f64], gap: f64) -> Vec<(f64, f64)> {
    let free = (total - gap * (sizes.len().saturating_sub(1)) as f64).max(0.);
    let mut at = 0.;
    sizes
        .iter()
        .map(|share| {
            let size = (free * share).round();
            let part = (at, size);
            at += size + gap;
            part
        })
        .collect()
}

pub fn split_geometry(split: &SplitView, width: f64, height: f64) -> SplitGeometry {
    let horizontal = split.orientation == "horizontal";
    let slots = slots_of(split);
    let sizes: Vec<f64> = if split.sizes.len() == slots.len() {
        split.sizes.iter().map(|s| s.0).collect()
    } else {
        vec![1. / slots.len().max(1) as f64; slots.len()]
    };
    let mut geometry = SplitGeometry::default();
    let main = cut(if horizontal { width } else { height }, &sizes, PANE_GAP);
    for (i, slot) in slots.iter().enumerate() {
        let (start, size) = main[i];
        let slot_rect = if horizontal {
            Rect {
                x: start,
                y: 0.,
                width: size,
                height,
            }
        } else {
            Rect {
                x: 0.,
                y: start,
                width,
                height: size,
            }
        };
        if slot.len() == 1 {
            geometry.panes.push((slot[0].clone(), slot_rect));
        } else {
            let stack = split
                .stack
                .as_ref()
                .map_or([0.5, 0.5], |s| [s.sizes[0].0, s.sizes[1].0]);
            let inner = cut(
                if horizontal {
                    slot_rect.height
                } else {
                    slot_rect.width
                },
                &stack,
                PANE_GAP,
            );
            for (j, id) in slot.iter().enumerate() {
                let (s, z) = inner[j];
                let rect = if horizontal {
                    Rect {
                        y: s,
                        height: z,
                        ..slot_rect
                    }
                } else {
                    Rect {
                        x: s,
                        width: z,
                        ..slot_rect
                    }
                };
                geometry.panes.push((id.clone(), rect));
            }
            let first = inner[0].1;
            geometry.dividers.push(Divider {
                kind: DividerKind::Stack,
                vertical: !horizontal,
                rect: if horizontal {
                    Rect {
                        x: slot_rect.x,
                        y: first,
                        width: slot_rect.width,
                        height: PANE_GAP,
                    }
                } else {
                    Rect {
                        x: first,
                        y: slot_rect.y,
                        width: PANE_GAP,
                        height: slot_rect.height,
                    }
                },
            });
        }
        if i + 1 < slots.len() {
            geometry.dividers.push(Divider {
                kind: DividerKind::Root(i),
                vertical: horizontal,
                rect: if horizontal {
                    Rect {
                        x: start + size,
                        y: 0.,
                        width: PANE_GAP,
                        height,
                    }
                } else {
                    Rect {
                        x: 0.,
                        y: start + size,
                        width,
                        height: PANE_GAP,
                    }
                },
            });
        }
    }
    geometry
}

/// The shares after dragging the edge between parts `a` and `a + 1` by `delta` points of `total`: neither part gets
/// below `MIN_PANE` (or what it had, if less).
pub fn resize(sizes: &[f64], a: usize, delta: f64, total: f64) -> Vec<f64> {
    let free = (total - PANE_GAP * (sizes.len().saturating_sub(1)) as f64).max(1.);
    let mut px: Vec<f64> = sizes.iter().map(|share| share * free).collect();
    if a + 1 >= px.len() {
        return sizes.to_vec();
    }
    let pair = px[a] + px[a + 1];
    let min = MIN_PANE.min(px[a]).min(px[a + 1]);
    let left = (px[a] + delta).max(min).min(pair - min);
    px[a] = left;
    px[a + 1] = pair - left;
    px.iter().map(|p| p / free).collect()
}

/// Where a divider is sent.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DividerMove {
    /// By this many points, down or to the right.
    By(f64),
    /// As near the start, or the end, as the panes on its sides allow.
    Smallest,
    Largest,
    /// Every pane it's one of the dividers of gets the same share.
    Even,
}

/// The shares a divider moves, and which two of them are on its sides.
pub fn divider_sizes(split: &SplitView, kind: DividerKind) -> (Vec<f64>, usize) {
    match kind {
        DividerKind::Root(at) => (split.sizes.iter().map(|size| size.0).collect(), at),
        DividerKind::Stack => {
            let sizes = split.stack.as_ref().map(|stack| &stack.sizes);
            (
                sizes.map_or(vec![0.5; 2], |sizes| sizes.iter().map(|s| s.0).collect()),
                0,
            )
        }
    }
}

/// Moves a split's divider, along `total` points. False when it was there already.
pub fn move_divider(
    b: &mut Browser,
    split_id: &str,
    kind: DividerKind,
    to: DividerMove,
    total: f64,
) -> bool {
    let Some(split) = b.splits.get(split_id) else {
        return false;
    };
    let (sizes, at) = divider_sizes(split, kind);
    let next = match to {
        DividerMove::By(delta) => resize(&sizes, at, delta, total),
        DividerMove::Smallest => resize(&sizes, at, f64::NEG_INFINITY, total),
        DividerMove::Largest => resize(&sizes, at, f64::INFINITY, total),
        DividerMove::Even => vec![1. / sizes.len().max(1) as f64; sizes.len()],
    };
    if next == sizes {
        return false;
    }
    set_divider(b, split_id, kind, next);
    true
}

/// Gives a split's panes the shares `divider_sizes` reads.
pub fn set_divider(b: &mut Browser, split_id: &str, kind: DividerKind, sizes: Vec<f64>) {
    match (kind, sizes.as_slice()) {
        (DividerKind::Root(_), _) => b.update_split(split_id, Some(sizes), None),
        (DividerKind::Stack, &[first, second]) => {
            b.update_split(split_id, None, Some([first, second]));
        }
        _ => {}
    }
}

/// The share of the two panes beside a divider that the first has, and the least and most it can: 0 to 100.
pub fn divider_share(sizes: &[f64], at: usize, total: f64) -> Option<[f64; 3]> {
    let share = |delta: f64| {
        let sizes = resize(sizes, at, delta, total);
        let (first, second) = (*sizes.get(at)?, *sizes.get(at + 1)?);
        Some((first / (first + second) * 100.).round())
    };
    Some([share(0.)?, share(f64::NEG_INFINITY)?, share(f64::INFINITY)?])
}

#[cfg(test)]
mod tests {
    use super::*;
    use bay_state::store::{CreateWindow, OpenPane, SplitSide, resolve_typed};

    const TOTAL: f64 = 1007.;

    fn split(sides: &[SplitSide]) -> (Browser, String) {
        let mut b = Browser::new(resolve_typed, crate::clock::now_ms);
        let w = b.create_window(CreateWindow {
            url: Some("https://a.example/".into()),
            ..Default::default()
        });
        let mut id = String::new();
        for &side in sides {
            let pane = OpenPane {
                side,
                ..Default::default()
            };
            id = b.open_split_pane(&w, pane).unwrap().1;
        }
        (b, id)
    }

    fn widths(b: &Browser, id: &str) -> Vec<f64> {
        let geometry = split_geometry(&b.splits[id], TOTAL, 800.);
        geometry.panes.iter().map(|(_, rect)| rect.width).collect()
    }

    #[test]
    fn keys_move_a_divider_between_its_limits() {
        let (mut b, id) = split(&[SplitSide::Right]);
        let root = DividerKind::Root(0);
        let mut go = |to| {
            let moved = move_divider(&mut b, &id, root, to, TOTAL);
            (moved, widths(&b, &id))
        };
        assert_eq!(go(DividerMove::By(DIVIDER_STEP)), (true, vec![516., 484.]));
        assert_eq!(go(DividerMove::By(-DIVIDER_LEAP)), (true, vec![436., 564.]));
        assert_eq!(go(DividerMove::Smallest), (true, vec![220., 780.]));
        assert!(!go(DividerMove::By(-DIVIDER_STEP)).0);
        assert_eq!(go(DividerMove::Largest), (true, vec![780., 220.]));
        assert_eq!(go(DividerMove::Even), (true, vec![500., 500.]));
        assert!(!go(DividerMove::Even).0);
    }

    #[test]
    fn a_divider_moves_only_the_panes_beside_it() {
        let (mut b, id) = split(&[SplitSide::Right, SplitSide::Right]);
        let before = b.splits[&id].sizes.clone();
        assert!(move_divider(
            &mut b,
            &id,
            DividerKind::Root(1),
            DividerMove::By(40.),
            TOTAL
        ));
        let after = b.splits[&id].sizes.clone();
        assert_eq!(after[0], before[0]);
        assert!(after[1].0 > before[1].0 && after[2].0 < before[2].0);
        assert!(move_divider(
            &mut b,
            &id,
            DividerKind::Root(1),
            DividerMove::Even,
            TOTAL
        ));
        assert_eq!(
            divider_sizes(&b.splits[&id], DividerKind::Root(0)).0,
            [1. / 3.; 3]
        );
    }

    #[test]
    fn a_stacked_pairs_divider_leaves_the_split_alone() {
        let (mut b, id) = split(&[SplitSide::Right, SplitSide::Bottom]);
        let root = b.splits[&id].sizes.clone();
        assert!(move_divider(
            &mut b,
            &id,
            DividerKind::Stack,
            DividerMove::Smallest,
            TOTAL
        ));
        assert_eq!(b.splits[&id].sizes, root);
        let (sizes, at) = divider_sizes(&b.splits[&id], DividerKind::Stack);
        assert_eq!(divider_share(&sizes, at, TOTAL), Some([22., 22., 78.]));
    }

    #[test]
    fn a_share_says_where_a_divider_is_and_can_go() {
        assert_eq!(divider_share(&[0.5, 0.5], 0, TOTAL), Some([50., 22., 78.]));
        // Panes narrower than the least keep what they have.
        assert_eq!(divider_share(&[0.5, 0.5], 0, 307.), Some([50., 50., 50.]));
        assert_eq!(divider_share(&[1.], 0, TOTAL), None);
    }
}
