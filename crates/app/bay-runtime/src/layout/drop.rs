//! The pointer is in page-card coordinates, in the same logical points as split_geometry.
use super::{MIN_PANE, Rect, SplitGeometry, split_geometry};
use bay_state::{Browser, store::SplitSide};

#[derive(Clone, Debug, PartialEq)]
pub enum Placement {
    Merge(SplitSide),
    Swap,
    Detach,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Landing {
    pub source: String,
    pub anchor: String,
    pub placement: Placement,
    pub geometry: SplitGeometry,
}

fn fractions(r: Rect, point: (f64, f64)) -> Option<(f64, f64)> {
    let x = (point.0 - r.x) / r.width;
    let y = (point.1 - r.y) / r.height;
    ((0.0..1.0).contains(&x) && (0.0..1.0).contains(&y)).then_some((x, y))
}

fn side(x: f64, y: f64) -> SplitSide {
    if x.min(1. - x) <= y.min(1. - y) {
        if x < 0.5 {
            SplitSide::Left
        } else {
            SplitSide::Right
        }
    } else if y < 0.5 {
        SplitSide::Top
    } else {
        SplitSide::Bottom
    }
}

/// Also used by the keyboard menu, including on windows too small for another pane.
pub fn merge(
    b: &Browser,
    window: &str,
    source: &str,
    anchor: &str,
    side: SplitSide,
    size: (f64, f64),
) -> Option<Landing> {
    let active = b.active_tab_id_ref(window, None)?;
    if anchor != active && !b.split_of(active)?.tab_ids.iter().any(|id| id == anchor) {
        return None;
    }
    let next = b.preview_split_pane(window, anchor, source, side)?;
    let geometry = split_geometry(&next, size.0, size.1);
    if !geometry
        .panes
        .iter()
        .all(|(_, r)| r.width >= MIN_PANE && r.height >= MIN_PANE)
    {
        return None;
    }
    Some(Landing {
        source: source.into(),
        anchor: anchor.into(),
        placement: Placement::Merge(side),
        geometry,
    })
}

/// A divider is never a destination. Within an existing split, a sibling swaps slots and
/// only the middle of a pane's own body detaches it. Moving back over its edge cancels.
pub fn landing(
    b: &Browser,
    window: &str,
    source: &str,
    size: (f64, f64),
    point: (f64, f64),
) -> Option<Landing> {
    let full = Rect {
        width: size.0,
        height: size.1,
        ..Rect::default()
    };
    let (x, y) = fractions(full, point)?;
    let active = b.active_tab_id_ref(window, None)?;
    let Some(split) = b.split_of(active) else {
        return merge(b, window, source, active, side(x, y), size);
    };
    let current = split_geometry(split, size.0, size.1);
    let (i, (x, y)) = current
        .panes
        .iter()
        .enumerate()
        .find_map(|(i, (_, r))| Some((i, fractions(*r, point)?)))?;
    let anchor = &current.panes[i].0;
    let Some(j) = split.tab_ids.iter().position(|id| id == source) else {
        return merge(b, window, source, anchor, side(x, y), size);
    };
    if b.shown_elsewhere(source, window) {
        return None;
    }
    let (placement, geometry) = if i == j {
        if !(0.25..=0.75).contains(&x) || !(0.25..=0.75).contains(&y) {
            return None;
        }
        (
            Placement::Detach,
            SplitGeometry {
                panes: vec![(source.to_owned(), full)],
                dividers: vec![],
            },
        )
    } else {
        let mut next = split.clone();
        next.tab_ids.swap(i, j);
        (Placement::Swap, split_geometry(&next, size.0, size.1))
    };
    Some(Landing {
        source: source.into(),
        anchor: anchor.clone(),
        placement,
        geometry,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use bay_state::store::{CreateWindow, NewTab, OpenPane, resolve_typed};

    fn setup() -> (Browser, String, Vec<String>) {
        let mut b = Browser::new(resolve_typed, crate::clock::now_ms);
        let w = b.create_window(CreateWindow {
            url: Some("https://a.example/".into()),
            ..Default::default()
        });
        let mut ids = vec![b.active_tab_id(&w, None).unwrap()];
        for i in 1..=4 {
            ids.push(
                b.new_tab(
                    &w,
                    NewTab {
                        url: Some(format!("https://b.example/{i}")),
                        background: true,
                        ..Default::default()
                    },
                )
                .unwrap(),
            );
        }
        (b, w, ids)
    }

    #[test]
    fn four_edges_and_stacked_preview_match_commit_at_fractional_scales() {
        use SplitSide::*;
        for scale in [1., 1.25, 1.5, 2.] {
            let size = (2160. / scale, 1400. / scale);
            for (edge, x, y) in [
                (Left, 0.01, 0.5),
                (Right, 0.99, 0.5),
                (Top, 0.5, 0.01),
                (Bottom, 0.5, 0.99),
            ] {
                let (mut b, w, t) = setup();
                let order = b.view_tab_ids(&w, None);
                let preview = landing(&b, &w, &t[1], size, (x * size.0, y * size.1)).unwrap();
                assert_eq!(preview.placement, Placement::Merge(edge));
                assert_eq!(b.view_tab_ids(&w, None), order);
                assert_eq!(b.active_tab_id_ref(&w, None), Some(t[0].as_str()));
                assert!(b.splits.is_empty());
                b.open_split_pane(
                    &w,
                    OpenPane {
                        tab_id: Some(t[1].clone()),
                        side: edge,
                        ..Default::default()
                    },
                )
                .unwrap();
                let split = b.split_of(&t[1]).unwrap();
                assert_eq!(preview.geometry, split_geometry(split, size.0, size.1));
                let id = split.id.clone();
                b.update_split(&id, Some(vec![0.41, 0.59]), None);
                let r = split_geometry(&b.splits[&id], size.0, size.1)
                    .panes
                    .iter()
                    .find(|(id, _)| *id == t[0])
                    .unwrap()
                    .1;
                let (point, stacked) = match edge {
                    Left | Right => ((r.x + 0.5 * r.width, r.y + 1.), Top),
                    Top | Bottom => ((r.x + 1., r.y + 0.5 * r.height), Left),
                };
                let third = landing(&b, &w, &t[2], size, point).unwrap();
                assert_eq!(third.placement, Placement::Merge(stacked));
                assert_eq!(third.anchor, t[0]);
                b.open_split_pane(
                    &w,
                    OpenPane {
                        tab_id: Some(t[2].clone()),
                        anchor_tab_id: Some(t[0].clone()),
                        side: stacked,
                        ..Default::default()
                    },
                )
                .unwrap();
                assert_eq!(
                    third.geometry,
                    split_geometry(&b.splits[&id], size.0, size.1)
                );
                // A fourth goes across the other of the first two, and there's no room for a fifth.
                let r = third.geometry.panes.iter().find(|(id, _)| *id == t[1]);
                let r = r.unwrap().1;
                let point = match edge {
                    Left | Right => (r.x + 0.5 * r.width, r.y + 1.),
                    Top | Bottom => (r.x + 1., r.y + 0.5 * r.height),
                };
                let fourth = landing(&b, &w, &t[3], size, point).unwrap();
                assert_eq!(fourth.placement, Placement::Merge(stacked));
                b.open_split_pane(
                    &w,
                    OpenPane {
                        tab_id: Some(t[3].clone()),
                        anchor_tab_id: Some(t[1].clone()),
                        side: stacked,
                        ..Default::default()
                    },
                )
                .unwrap();
                let split = &b.splits[&id];
                assert_eq!(fourth.geometry, split_geometry(split, size.0, size.1));
                assert_eq!(split.stacks.len(), 2);
                assert!(landing(&b, &w, &t[4], size, point).is_none());
            }
        }
    }

    #[test]
    fn invalid_or_cancelled_drag_does_not_edit_or_focus() {
        let (mut b, w, t) = setup();
        let size = (1007., 700.);
        let point = (5., 350.);
        assert!(landing(&b, &w, &t[0], size, point).is_none());
        assert!(landing(&b, &w, &t[1], (420., 700.), point).is_none());
        let other = b.create_window(CreateWindow {
            incognito: true,
            ..Default::default()
        });
        assert!(landing(&b, &w, &b.active_tab_id(&other, None).unwrap(), size, point).is_none());
        let split = b.create_split(&t[..2], "horizontal").unwrap();
        let original = b.splits[&split].clone();
        for p in [(501., 300.), (-1., 150.), (1007., 200.)] {
            assert!(landing(&b, &w, &t[2], size, p).is_none());
        }
        assert_eq!(
            landing(&b, &w, &t[1], size, point).unwrap().placement,
            Placement::Swap
        );
        assert_eq!(
            landing(&b, &w, &t[1], size, (750., 320.))
                .unwrap()
                .placement,
            Placement::Detach
        );
        assert!(landing(&b, &w, &t[0], size, point).is_none());
        assert_eq!(b.splits[&split], original);
        assert_eq!(b.active_tab_id_ref(&w, None), Some(t[0].as_str()));
    }

    #[test]
    fn reordering_and_detaching_keep_tab_identity_and_undo_the_exact_layout() {
        let (mut b, w, t) = setup();
        let id = b.create_split(&t[..3], "horizontal").unwrap();
        b.update_split(&id, Some(vec![0.3, 0.3, 0.4]), None);
        let original = b.splits[&id].clone();
        let size = (1200., 700.);
        let plan = landing(&b, &w, &t[0], size, (1100., 350.)).unwrap();
        assert_eq!(plan.placement, Placement::Swap);
        b.record_sidebar_edit(Some(&w), |b| b.move_pane(&t[0], 2));
        assert_eq!(
            plan.geometry,
            split_geometry(&b.splits[&id], size.0, size.1)
        );
        assert_eq!(b.active_tab_id_ref(&w, None), Some(t[0].as_str()));
        let moved = b.splits[&id].clone();
        let plan = landing(&b, &w, &t[0], size, (972., 350.)).unwrap();
        assert_eq!(plan.placement, Placement::Detach);
        b.record_sidebar_edit(Some(&w), |b| b.remove_tab_from_split(&t[0]));
        assert!(b.split_of(&t[0]).is_none());
        assert!(b.tabs.contains_key(&t[0]));
        assert!(b.undo_sidebar_edit(&w).is_some());
        assert_eq!(b.splits[&id], moved);
        assert!(b.undo_sidebar_edit(&w).is_some());
        assert_eq!(b.splits[&id], original);
    }

    #[test]
    fn closing_a_pane_keeps_siblings_in_front_and_running_even_when_pinned() {
        for pinned in [true, false] {
            let (mut b, w, t) = setup();
            let split = b.create_split(&t[..3], "horizontal").unwrap();
            if pinned {
                b.pin_rows(&t[..3], true);
                assert!(b.is_pinned_split(&b.splits[&split]));
            }
            b.activate(&t[1], Some(&w));
            b.close_pane(&w, &t[1]);
            assert_eq!(b.splits[&split].tab_ids, [t[0].clone(), t[2].clone()]);
            assert!(
                b.splits[&split]
                    .tab_ids
                    .iter()
                    .all(|id| !b.tabs[id].is_unloaded())
            );
            assert_eq!(b.active_tab_id_ref(&w, None), Some(t[0].as_str()));
            b.close_pane(&w, &t[2]);
            assert!(!b.splits.contains_key(&split));
            assert_eq!(b.active_tab_id_ref(&w, None), Some(t[0].as_str()));
            assert!(!b.tabs[&t[0]].is_unloaded());
        }
    }
}
