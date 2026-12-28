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

/// A divider between two parts of a split.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DividerKind {
    /// Between a slot and the next.
    Root(usize),
    /// In the stack that starts at the split's pane `index`, between its pane `at` and the next.
    Stack { index: usize, at: usize },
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
        .enumerate()
        .map(|(i, share)| {
            let remaining = (total - at).max(0.);
            let size = if i + 1 == sizes.len() {
                remaining
            } else {
                (free * share).round().min(remaining)
            };
            let part = (at, size);
            at += size + gap;
            part
        })
        .collect()
}

/// `area` cut into columns, or into rows.
fn cut_area(area: Rect, sizes: &[f64], columns: bool) -> Vec<Rect> {
    let total = if columns { area.width } else { area.height };
    cut(total, sizes, PANE_GAP)
        .into_iter()
        .map(|(start, size)| {
            if columns {
                Rect {
                    x: area.x + start,
                    width: size,
                    ..area
                }
            } else {
                Rect {
                    y: area.y + start,
                    height: size,
                    ..area
                }
            }
        })
        .collect()
}

/// The gap after a column, or after a row.
fn gap_after(part: Rect, column: bool) -> Rect {
    if column {
        Rect {
            x: part.x + part.width,
            width: PANE_GAP,
            ..part
        }
    } else {
        Rect {
            y: part.y + part.height,
            height: PANE_GAP,
            ..part
        }
    }
}

pub fn split_geometry(split: &SplitView, width: f64, height: f64) -> SplitGeometry {
    let horizontal = split.orientation == "horizontal";
    let card = Rect {
        width,
        height,
        ..Rect::default()
    };
    let slots = slots_of(split);
    let sizes: Vec<f64> = slots.iter().map(|slot| slot.share).collect();
    let mut geometry = SplitGeometry::default();
    let places = cut_area(card, &sizes, horizontal);
    for (i, (slot, &place)) in slots.iter().zip(&places).enumerate() {
        let index = geometry.panes.len();
        let shares: Vec<f64> = slot.panes.iter().map(|pane| pane.1).collect();
        let rects = cut_area(place, &shares, !horizontal);
        for (at, ((id, _), &rect)) in slot.panes.iter().zip(&rects).enumerate() {
            geometry.panes.push((id.clone(), rect));
            if at + 1 < rects.len() {
                geometry.dividers.push(Divider {
                    kind: DividerKind::Stack { index, at },
                    vertical: !horizontal,
                    rect: gap_after(rect, !horizontal),
                });
            }
        }
        if i + 1 < slots.len() {
            geometry.dividers.push(Divider {
                kind: DividerKind::Root(i),
                vertical: horizontal,
                rect: gap_after(place, horizontal),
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
    let left = (px[a] + delta)
        .max(MIN_PANE.min(px[a]))
        .min(pair - MIN_PANE.min(px[a + 1]));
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
        DividerKind::Stack { index, at } => {
            let sizes = split.stack_at(index).map(|stack| &stack.sizes);
            let sizes = sizes.into_iter().flatten().map(|size| size.0).collect();
            (sizes, at)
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
    match kind {
        DividerKind::Root(_) => b.update_split(split_id, Some(sizes), None),
        DividerKind::Stack { index, .. } => {
            b.update_split(split_id, None, Some((index, sizes)));
        }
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

    #[test]
    fn rounded_panes_fill_the_card_and_keep_independent_limits() {
        for (width, n) in [(1008., 2), (1014., 3)] {
            let parts = cut(width, &vec![1. / n as f64; n], PANE_GAP);
            let (start, last) = parts[n - 1];
            assert_eq!(start + last, width);
        }
        assert_eq!(resize(&[0.3, 0.7], 0, 500., 507.), [0.56, 0.44]);
    }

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
            DividerKind::Stack { index: 1, at: 0 },
            DividerMove::Smallest,
            TOTAL
        ));
        assert_eq!(b.splits[&id].sizes, root);
        let (sizes, at) = divider_sizes(&b.splits[&id], DividerKind::Stack { index: 1, at: 0 });
        assert_eq!(divider_share(&sizes, at, TOTAL), Some([22., 22., 78.]));
    }

    /// Four panes cover the card with a gap between each two, and each divider sits in one.
    #[test]
    fn four_panes_fill_the_card_and_every_divider_moves() {
        use SplitSide::{Bottom, Right};
        let count = |b: &Browser, id: &str| {
            let g = split_geometry(&b.splits[id], TOTAL, 807.);
            (g.panes.len(), g.dividers.len())
        };
        // Each new pane opens beside the one before: four columns, a stack of three, and two of two.
        for sides in [[Right; 3], [Right, Bottom, Bottom], [Bottom, Right, Bottom]] {
            let (b, id) = split(&sides);
            assert_eq!(count(&b, &id), (4, 3), "{sides:?}");
        }
        let (mut b, id) = split(&[Right, Bottom]);
        let w = b.windows.keys().next().unwrap().clone();
        let first = b.splits[&id].tab_ids[0].clone();
        let pane = OpenPane {
            anchor_tab_id: Some(first),
            side: Bottom,
            ..Default::default()
        };
        b.open_split_pane(&w, pane).unwrap();
        let g = split_geometry(&b.splits[&id], TOTAL, 807.);
        let at = |x, y| Rect {
            x,
            y,
            width: 500.,
            height: 400.,
        };
        let places: Vec<Rect> = g.panes.iter().map(|pane| pane.1).collect();
        assert_eq!(
            places,
            [at(0., 0.), at(0., 407.), at(507., 0.), at(507., 407.)]
        );
        let kinds: Vec<_> = g.dividers.iter().map(|d| (d.kind, d.vertical)).collect();
        assert_eq!(
            kinds,
            [
                (DividerKind::Stack { index: 0, at: 0 }, false),
                (DividerKind::Root(0), true),
                (DividerKind::Stack { index: 2, at: 0 }, false),
            ]
        );
        for divider in g.dividers {
            let before = split_geometry(&b.splits[&id], TOTAL, 807.);
            let total = if divider.vertical { TOTAL } else { 807. };
            assert!(move_divider(
                &mut b,
                &id,
                divider.kind,
                DividerMove::By(40.),
                total
            ));
            let after = split_geometry(&b.splits[&id], TOTAL, 807.);
            let moved = before
                .panes
                .iter()
                .zip(&after.panes)
                .filter(|(a, b)| a != b);
            // The one between the columns moves them all, and one in a column only its two.
            assert_eq!(moved.count(), if divider.vertical { 4 } else { 2 });
        }
    }

    #[test]
    fn a_share_says_where_a_divider_is_and_can_go() {
        assert_eq!(divider_share(&[0.5, 0.5], 0, TOTAL), Some([50., 22., 78.]));
        // Panes narrower than the least keep what they have.
        assert_eq!(divider_share(&[0.5, 0.5], 0, 307.), Some([50., 50., 50.]));
        assert_eq!(divider_share(&[1.], 0, TOTAL), None);
    }
}
